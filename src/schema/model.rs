//! The typed schema model: parses raw definitions, indexes them by name
//! (case-insensitive, alias-aware), and resolves SUP inheritance.

use std::collections::{BTreeSet, HashMap, HashSet};

use chumsky::Parser;
use ldap_types::schema::{
    attribute_type_parser, object_class_parser, AttributeType, ObjectClass, ObjectClassType,
};

use crate::ldap::worker::RawSubschema;
use crate::schema::syntax::{classify_syntax, FieldKind};

pub struct SchemaModel {
    object_classes: Vec<ObjectClass>,
    attribute_types: Vec<AttributeType>,
    oc_by_name: HashMap<String, usize>, // lowercased name (incl. aliases) -> index
    at_by_name: HashMap<String, usize>,
    /// Definitions the server returned that we could not parse (diagnostics).
    pub warnings: Vec<String>,
}

/// Resolved required/optional attributes for a set of object classes.
/// Names are canonical (the attribute type's primary name when known).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ResolvedAttributes {
    pub must: BTreeSet<String>,
    pub may: BTreeSet<String>,
}

/// Remove every RFC 4512 extension (`X-NAME qdstrings`) from a schema description
/// except the ones in `keep`. `ldap-types` rejects any extension it does not know,
/// and a rejected definition is dropped from the model: OpenLDAP 2.4's memberof
/// overlay tags `memberOf` with `X-ORIGIN`, so the attribute vanished. Quoted text
/// (e.g. a `DESC` that mentions `X-`) is copied untouched.
fn strip_unknown_extensions(desc: &str, keep: &[&str]) -> String {
    let b = desc.as_bytes();
    let mut out = String::with_capacity(desc.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'\'' => {
                // Copy a quoted string verbatim.
                let end = desc[i + 1..].find('\'').map_or(b.len(), |e| i + 1 + e + 1);
                out.push_str(&desc[i..end]);
                i = end;
            }
            b'X' if desc[i..].starts_with("X-") && (i == 0 || b[i - 1].is_ascii_whitespace()) => {
                let name_end = desc[i..]
                    .find(|c: char| c.is_ascii_whitespace() || c == '\'' || c == '(')
                    .map_or(b.len(), |e| i + e);
                if keep
                    .iter()
                    .any(|k| k.eq_ignore_ascii_case(&desc[i..name_end]))
                {
                    out.push_str(&desc[i..name_end]);
                    i = name_end;
                    continue;
                }
                // Skip the name, then its qdstrings: one `'..'` or a `( '..' .. )` list.
                let mut j = name_end;
                while j < b.len() && b[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j < b.len() && b[j] == b'(' {
                    let mut in_quote = false;
                    while j < b.len() {
                        match b[j] {
                            b'\'' => in_quote = !in_quote,
                            b')' if !in_quote => {
                                j += 1;
                                break;
                            }
                            _ => {}
                        }
                        j += 1;
                    }
                } else if j < b.len() && b[j] == b'\'' {
                    j = desc[j + 1..].find('\'').map_or(b.len(), |e| j + 1 + e + 1);
                }
                // Drop the whitespace before the extension too.
                while out.ends_with(' ') {
                    out.pop();
                }
                i = j;
            }
            _ => {
                let c = desc[i..].chars().next().expect("in bounds");
                out.push(c);
                i += c.len_utf8();
            }
        }
    }
    out
}

impl SchemaModel {
    pub fn from_raw(raw: &RawSubschema) -> SchemaModel {
        let mut warnings = Vec::new();

        // Stripped up front: the parsers borrow their input for their lifetime.
        let ocs: Vec<String> = raw
            .object_classes
            .iter()
            .map(|d| strip_unknown_extensions(d, &[]))
            .collect();
        let ats: Vec<String> = raw
            .attribute_types
            .iter()
            .map(|d| strip_unknown_extensions(d, &["X-ORDERED"]))
            .collect();

        let oc_parser = object_class_parser();
        let mut object_classes = Vec::new();
        for desc in &ocs {
            match oc_parser.parse(desc.as_str()).into_result() {
                Ok(oc) => object_classes.push(oc),
                Err(errs) => {
                    warnings.push(format!("objectClass parse error in {desc:?}: {errs:?}"))
                }
            }
        }

        let at_parser = attribute_type_parser();
        let mut attribute_types = Vec::new();
        for desc in &ats {
            match at_parser.parse(desc.as_str()).into_result() {
                Ok(at) => attribute_types.push(at),
                Err(errs) => {
                    warnings.push(format!("attributeType parse error in {desc:?}: {errs:?}"))
                }
            }
        }

        let mut oc_by_name = HashMap::new();
        for (i, oc) in object_classes.iter().enumerate() {
            for n in &oc.name {
                oc_by_name.insert(n.to_string().to_lowercase(), i);
            }
        }
        let mut at_by_name = HashMap::new();
        for (i, at) in attribute_types.iter().enumerate() {
            for n in &at.name {
                at_by_name.insert(n.to_string().to_lowercase(), i);
            }
        }

        SchemaModel {
            object_classes,
            attribute_types,
            oc_by_name,
            at_by_name,
            warnings,
        }
    }

    pub fn object_class(&self, name: &str) -> Option<&ObjectClass> {
        self.oc_by_name
            .get(&name.to_lowercase())
            .map(|&i| &self.object_classes[i])
    }

    pub fn attribute_type(&self, name: &str) -> Option<&AttributeType> {
        self.at_by_name
            .get(&name.to_lowercase())
            .map(|&i| &self.attribute_types[i])
    }

    pub fn object_class_count(&self) -> usize {
        self.object_classes.len()
    }

    pub fn attribute_type_count(&self) -> usize {
        self.attribute_types.len()
    }

    /// The canonical (primary) name of an attribute, or the referenced name if
    /// the attribute type is unknown. Lets set operations dedup consistently.
    fn canonical_attr(&self, referenced: &str) -> String {
        self.attribute_type(referenced)
            .and_then(|at| at.name.first())
            .map(|n| n.to_string())
            .unwrap_or_else(|| referenced.to_string())
    }

    /// Resolve the effective MUST/MAY attributes for a set of object classes,
    /// walking SUP inheritance. An attribute required by any class is MUST and
    /// is excluded from MAY.
    pub fn effective_attributes(&self, object_classes: &[&str]) -> ResolvedAttributes {
        let mut must = BTreeSet::new();
        let mut may = BTreeSet::new();
        let mut visited = HashSet::new();
        for &name in object_classes {
            self.collect_class(name, &mut must, &mut may, &mut visited);
        }
        // An attribute required by any class is MUST; drop it from MAY. Compare
        // case-insensitively so an undefined attribute referenced with differing
        // case across classes is still deduplicated (display case is preserved).
        may.retain(|m| !must.iter().any(|r| r.eq_ignore_ascii_case(m)));
        ResolvedAttributes { must, may }
    }

    fn collect_class(
        &self,
        name: &str,
        must: &mut BTreeSet<String>,
        may: &mut BTreeSet<String>,
        visited: &mut HashSet<String>,
    ) {
        if !visited.insert(name.to_lowercase()) {
            return; // already processed (also guards against SUP cycles)
        }
        let Some(oc) = self.object_class(name) else {
            return;
        };
        // Clone the referenced names out before recursing (avoids borrow conflicts).
        let must_names: Vec<String> = oc.must.iter().map(|a| a.to_string()).collect();
        let may_names: Vec<String> = oc.may.iter().map(|a| a.to_string()).collect();
        let sups: Vec<String> = oc.sup.iter().map(|s| s.to_string()).collect();
        for a in must_names {
            let c = self.canonical_attr(&a);
            must.insert(c);
        }
        for a in may_names {
            let c = self.canonical_attr(&a);
            may.insert(c);
        }
        for sup in sups {
            self.collect_class(&sup, must, may, visited);
        }
    }

    /// The FieldKind of an attribute, following the SUP chain to find the first
    /// declared SYNTAX. Defaults to Text when no syntax is found.
    pub fn field_kind(&self, attr_name: &str) -> FieldKind {
        let mut current = self.attribute_type(attr_name);
        for _ in 0..64 {
            // bounded against malformed SUP cycles
            let Some(at) = current else {
                break;
            };
            if let Some(syntax) = &at.syntax {
                return classify_syntax(&syntax.oid);
            }
            current = at
                .sup
                .as_ref()
                .and_then(|s| self.attribute_type(&s.to_string()));
        }
        FieldKind::Text
    }

    /// Whether an attribute is single-valued, following the SUP chain the same
    /// way [`field_kind`](Self::field_kind) does: the first attribute type in the
    /// chain that is declared `SINGLE-VALUE` makes it single-valued. Unknown
    /// attributes default to multi-valued (`false`).
    pub fn is_single_value(&self, attr_name: &str) -> bool {
        let mut current = self.attribute_type(attr_name);
        for _ in 0..64 {
            // bounded against malformed SUP cycles
            let Some(at) = current else {
                break;
            };
            if at.single_value {
                return true;
            }
            current = at
                .sup
                .as_ref()
                .and_then(|s| self.attribute_type(&s.to_string()));
        }
        false
    }

    /// Returns `true` if the server marks this attribute type `NO-USER-MODIFICATION`
    /// (e.g. operational attributes maintained by overlays). Unknown attrs → `false`.
    pub fn is_readonly_attr(&self, attr_name: &str) -> bool {
        self.attribute_type(attr_name)
            .map(|at| at.no_user_modification)
            .unwrap_or(false)
    }

    /// Returns `true` if the server marks this attribute type operational (a `USAGE`
    /// other than `userApplications`). A `*` read never returns such an attribute;
    /// the client has to name it. OpenLDAP 2.4's memberof overlay declares
    /// `memberOf` this way (`USAGE dSAOperation`). Unknown attrs → `false`.
    pub fn is_operational_attr(&self, attr_name: &str) -> bool {
        self.attribute_type(attr_name)
            .and_then(|at| at.usage.as_ref())
            .is_some_and(|u| !u.0.eq_ignore_ascii_case("userApplications"))
    }

    /// Whether `name` is a STRUCTURAL object class. Unknown classes → `false`.
    pub fn is_structural(&self, name: &str) -> bool {
        self.object_class(name)
            .map(|oc| oc.object_class_type == ObjectClassType::Structural)
            .unwrap_or(false)
    }

    /// Every (transitive) superclass of `name`, as lowercased names (primary names
    /// and aliases, plus the spelling the SUP reference used). Excludes `name`
    /// itself. Guarded against SUP cycles.
    pub fn superclasses(&self, name: &str) -> HashSet<String> {
        let mut out = HashSet::new();
        let mut stack: Vec<String> = self
            .object_class(name)
            .map(|oc| oc.sup.iter().map(|s| s.to_string()).collect())
            .unwrap_or_default();
        while let Some(s) = stack.pop() {
            if !out.insert(s.to_lowercase()) {
                continue;
            }
            if let Some(oc) = self.object_class(&s) {
                for n in &oc.name {
                    out.insert(n.to_string().to_lowercase());
                }
                stack.extend(oc.sup.iter().map(|x| x.to_string()));
            }
        }
        out
    }

    /// The structural class of an entry with object classes `ocs`: among the
    /// STRUCTURAL ones, the most specific (the one that is no other's superclass
    /// along the SUP chain). Unrelated structural classes: the first in `ocs`
    /// order. Returns the schema's primary name. `None` when no class is known
    /// to be structural.
    pub fn structural_class(&self, ocs: &[String]) -> Option<String> {
        let structurals: Vec<&String> = ocs.iter().filter(|o| self.is_structural(o)).collect();
        let supers: HashSet<String> = structurals
            .iter()
            .flat_map(|o| self.superclasses(o))
            .collect();
        let pick = structurals
            .into_iter()
            .find(|o| !supers.contains(&o.to_lowercase()))?;
        Some(
            self.object_class(pick)
                .and_then(|oc| oc.name.first())
                .map(|n| n.to_string())
                .unwrap_or_else(|| pick.clone()),
        )
    }

    /// Two STRUCTURAL classes in `ocs` that do not share a SUP chain (neither
    /// is a superclass of the other), as `(first, second)` in `ocs` order. An
    /// entry may hold only one structural chain, so the server rejects such a
    /// set. `None` when the structural classes form one chain (or there are
    /// fewer than two). Unknown classes are ignored.
    pub fn unrelated_structurals(&self, ocs: &[String]) -> Option<(String, String)> {
        let structurals: Vec<&String> = ocs.iter().filter(|o| self.is_structural(o)).collect();
        for (i, a) in structurals.iter().enumerate() {
            let a_sup = self.superclasses(a);
            for b in &structurals[i + 1..] {
                if a.eq_ignore_ascii_case(b) {
                    continue;
                }
                let related = a_sup.contains(&b.to_lowercase())
                    || self.superclasses(b).contains(&a.to_lowercase());
                if !related {
                    return Some(((*a).clone(), (*b).clone()));
                }
            }
        }
        None
    }

    /// All known objectClass primary names, sorted case-insensitively.
    /// Used to seed the objectClass picker candidate list.
    pub fn object_class_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .object_classes
            .iter()
            .filter_map(|oc| oc.name.first())
            .map(|n| n.to_string())
            .collect();
        names.sort_by_key(|a| a.to_lowercase());
        names
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ldap::worker::RawSubschema;

    fn raw() -> RawSubschema {
        RawSubschema {
            object_classes: vec![
                "( 2.5.6.0 NAME 'top' ABSTRACT MUST objectClass )".to_string(),
                "( 2.5.6.6 NAME 'person' SUP top STRUCTURAL MUST ( sn $ cn ) \
                  MAY ( userPassword $ description ) )"
                    .to_string(),
                "garbage not a definition".to_string(), // must be tolerated as a warning
            ],
            attribute_types: vec![
                "( 2.5.4.4 NAME ( 'sn' 'surname' ) SUP name )".to_string(),
                "( 2.5.4.3 NAME 'cn' SUP name )".to_string(),
            ],
            ldap_syntaxes: vec![],
        }
    }

    #[test]
    fn parses_and_counts_with_warnings() {
        let m = SchemaModel::from_raw(&raw());
        assert_eq!(m.object_class_count(), 2); // top + person; garbage skipped
        assert_eq!(m.attribute_type_count(), 2);
        assert_eq!(m.warnings.len(), 1); // the garbage line
    }

    #[test]
    fn lookup_is_case_insensitive_and_handles_aliases() {
        let m = SchemaModel::from_raw(&raw());
        assert!(m.object_class("PERSON").is_some());
        assert!(m.object_class("person").is_some());
        assert!(m.object_class("nope").is_none());
        // alias: 'surname' resolves to the same attribute as 'sn'
        assert!(m.attribute_type("surname").is_some());
        assert!(m.attribute_type("SN").is_some());
    }

    fn inheritance_raw() -> RawSubschema {
        RawSubschema {
            object_classes: vec![
                "( 2.5.6.0 NAME 'top' ABSTRACT MUST objectClass )".to_string(),
                "( 2.5.6.6 NAME 'person' SUP top STRUCTURAL MUST ( sn $ cn ) \
                  MAY ( userPassword $ description ) )"
                    .to_string(),
                "( 2.5.6.7 NAME 'organizationalPerson' SUP person STRUCTURAL \
                  MAY ( title $ ou ) )"
                    .to_string(),
                "( 2.16.840.1.113730.3.2.2 NAME 'inetOrgPerson' SUP organizationalPerson \
                  STRUCTURAL MAY ( mail $ givenName ) )"
                    .to_string(),
            ],
            attribute_types: vec![],
            ldap_syntaxes: vec![],
        }
    }

    #[test]
    fn effective_attributes_walk_the_sup_chain() {
        let m = SchemaModel::from_raw(&inheritance_raw());
        let r = m.effective_attributes(&["inetOrgPerson"]);
        // MUST inherited from person (and objectClass from top):
        assert!(r.must.contains("sn"), "must={:?}", r.must);
        assert!(r.must.contains("cn"));
        assert!(r.must.contains("objectClass"));
        // MAY from the chain:
        assert!(r.may.contains("mail"));
        assert!(r.may.contains("title"));
        assert!(r.may.contains("description"));
        // An attribute that is MUST anywhere must NOT also appear in MAY:
        assert!(!r.may.contains("sn"));
    }

    #[test]
    fn unknown_object_class_yields_empty() {
        let m = SchemaModel::from_raw(&inheritance_raw());
        assert_eq!(
            m.effective_attributes(&["doesNotExist"]),
            ResolvedAttributes::default()
        );
    }

    fn syntax_raw() -> RawSubschema {
        RawSubschema {
            object_classes: vec![],
            attribute_types: vec![
                // 'name' carries the DirectoryString syntax → Text.
                "( 2.5.4.41 NAME 'name' SYNTAX 1.3.6.1.4.1.1466.115.121.1.15{32768} )".to_string(),
                // 'sn' has NO syntax of its own; it must inherit from SUP name → Text.
                "( 2.5.4.4 NAME ( 'sn' 'surname' ) SUP name )".to_string(),
                // a boolean attribute, single-valued.
                "( 2.5.4.100 NAME 'flag' SYNTAX 1.3.6.1.4.1.1466.115.121.1.7 SINGLE-VALUE )"
                    .to_string(),
                // a DN-valued attribute.
                "( 2.5.4.49 NAME 'member' SYNTAX 1.3.6.1.4.1.1466.115.121.1.12 )".to_string(),
            ],
            ldap_syntaxes: vec![],
        }
    }

    #[test]
    fn field_kind_follows_syntax_and_sup_chain() {
        let m = SchemaModel::from_raw(&syntax_raw());
        assert_eq!(m.field_kind("name"), FieldKind::Text);
        assert_eq!(m.field_kind("sn"), FieldKind::Text); // inherited from name
        assert_eq!(m.field_kind("flag"), FieldKind::Boolean);
        assert_eq!(m.field_kind("member"), FieldKind::DistinguishedName);
        assert_eq!(m.field_kind("unknownAttr"), FieldKind::Text); // default
    }

    #[test]
    fn single_value_attr_is_flagged() {
        let m = SchemaModel::from_raw(&syntax_raw());
        // 'flag' is declared SINGLE-VALUE.
        assert!(m.is_single_value("flag"));
        assert!(m.is_single_value("FLAG")); // case-insensitive name lookup
    }

    #[test]
    fn multi_value_attr_is_not() {
        let m = SchemaModel::from_raw(&syntax_raw());
        assert!(!m.is_single_value("name"));
        assert!(!m.is_single_value("member"));
        assert!(!m.is_single_value("unknownAttr")); // default for unknown
    }

    #[test]
    fn undefined_attr_with_mixed_case_does_not_appear_in_both_sets() {
        // 'Foo'/'foo' are referenced but never defined as attribute types.
        // Canonicalization must still dedup them so MUST wins over MAY.
        let raw = RawSubschema {
            object_classes: vec![
                "( 1.1.1 NAME 'a' STRUCTURAL MUST Foo )".to_string(),
                "( 1.1.2 NAME 'b' SUP a STRUCTURAL MAY foo )".to_string(),
            ],
            attribute_types: vec![],
            ldap_syntaxes: vec![],
        };
        let m = SchemaModel::from_raw(&raw);
        let r = m.effective_attributes(&["b"]);
        assert!(
            r.must.iter().any(|a| a.eq_ignore_ascii_case("foo")),
            "must={:?}",
            r.must
        );
        assert!(
            !r.may.iter().any(|a| a.eq_ignore_ascii_case("foo")),
            "undefined attr in both sets; may={:?}",
            r.may
        );
    }

    #[test]
    fn object_class_names_returns_sorted_primary_names() {
        let m = SchemaModel::from_raw(&inheritance_raw());
        let names = m.object_class_names();
        // All four OCs in inheritance_raw: top, person, organizationalPerson, inetOrgPerson
        assert_eq!(names.len(), 4);
        // sorted case-insensitively
        assert!(names
            .windows(2)
            .all(|w| w[0].to_lowercase() <= w[1].to_lowercase()));
        // primary names present
        assert!(names.iter().any(|n| n == "inetOrgPerson"));
        assert!(names.iter().any(|n| n == "person"));
        assert!(names.iter().any(|n| n == "top"));
    }

    #[test]
    fn object_class_names_empty_schema() {
        let m = SchemaModel::from_raw(&RawSubschema {
            object_classes: vec![],
            attribute_types: vec![],
            ldap_syntaxes: vec![],
        });
        assert!(m.object_class_names().is_empty());
    }

    #[test]
    fn is_readonly_attr_no_user_modification() {
        let raw = RawSubschema {
            object_classes: vec![],
            attribute_types: vec![
                "( 2.5.18.1 NAME 'createTimestamp' \
                 SYNTAX 1.3.6.1.4.1.1466.115.121.1.24 \
                 SINGLE-VALUE NO-USER-MODIFICATION USAGE directoryOperation )"
                    .into(),
                // defined but user-modifiable — distinguishes from is_some() behavior
                "( 2.5.4.3 NAME 'cn' SUP name )".into(),
            ],
            ldap_syntaxes: vec![],
        };
        let m = SchemaModel::from_raw(&raw);
        assert!(m.is_readonly_attr("createTimestamp")); // flag present
        assert!(!m.is_readonly_attr("cn")); // defined but modifiable
        assert!(!m.is_readonly_attr("unknownAttr")); // unknown → false
    }

    #[test]
    fn strip_unknown_extensions_keeps_known_and_quoted_text() {
        let s = |d: &str| strip_unknown_extensions(d, &["X-ORDERED"]);
        assert_eq!(
            s("( 1.2 NAME 'm' DESC 'see X-ORIGIN' SYNTAX 1.3 X-ORIGIN 'iPlanet DA' )"),
            "( 1.2 NAME 'm' DESC 'see X-ORIGIN' SYNTAX 1.3 )"
        );
        assert_eq!(
            s("( 1.2 NAME 'm' X-ORIGIN ( 'RFC 4519' 'user defined' ) X-ORDERED 'VALUES' )"),
            "( 1.2 NAME 'm' X-ORDERED 'VALUES' )"
        );
        assert_eq!(
            s("( 1.2 NAME 'cn' SUP name )"),
            "( 1.2 NAME 'cn' SUP name )"
        );
    }

    #[test]
    fn x_origin_no_longer_drops_object_classes() {
        // 389 DS tags every definition with X-ORIGIN.
        let m = SchemaModel::from_raw(&RawSubschema {
            object_classes: vec![
                "( 2.5.6.0 NAME 'top' ABSTRACT MUST objectClass X-ORIGIN 'RFC 4512' )".into(),
            ],
            attribute_types: vec![],
            ldap_syntaxes: vec![],
        });
        assert!(m.object_class("top").is_some(), "{:?}", m.warnings);
    }

    #[test]
    fn is_operational_attr_reads_usage() {
        let raw = RawSubschema {
            object_classes: vec![],
            attribute_types: vec![
                // OpenLDAP 2.4 memberof overlay: operational, but no NO-USER-MODIFICATION
                // Verbatim from an OpenLDAP 2.4.48 subschema.
                "( 1.2.840.113556.1.2.102 NAME 'memberOf' DESC 'Group that the entry \
                 belongs to' EQUALITY distinguishedNameMatch \
                 SYNTAX 1.3.6.1.4.1.1466.115.121.1.12 USAGE dSAOperation \
                 X-ORIGIN 'iPlanet Delegated Administrator' )"
                    .into(),
                "( 2.5.4.3 NAME 'cn' SUP name USAGE userApplications )".into(),
                "( 2.5.4.4 NAME 'sn' SUP name )".into(),
            ],
            ldap_syntaxes: vec![],
        };
        let m = SchemaModel::from_raw(&raw);
        assert!(m.is_operational_attr("memberOf"));
        assert!(m.is_operational_attr("MEMBEROF")); // case-insensitive lookup
        assert!(!m.is_operational_attr("cn")); // explicit userApplications
        assert!(!m.is_operational_attr("sn")); // USAGE absent → userApplications
        assert!(!m.is_operational_attr("unknownAttr")); // unknown → false
    }

    fn structural_raw() -> RawSubschema {
        RawSubschema {
            object_classes: vec![
                "( 2.5.6.0 NAME 'top' ABSTRACT MUST objectClass )".to_string(),
                "( 2.5.6.6 NAME 'person' SUP top STRUCTURAL MUST ( sn $ cn ) )".to_string(),
                "( 2.5.6.7 NAME 'organizationalPerson' SUP person STRUCTURAL )".to_string(),
                "( 2.16.840.1.113730.3.2.2 NAME 'inetOrgPerson' SUP organizationalPerson STRUCTURAL )"
                    .to_string(),
                "( 1.3.6.1.1.1.2.0 NAME 'posixAccount' SUP top AUXILIARY )".to_string(),
                "( 2.5.6.9 NAME 'groupOfNames' SUP top STRUCTURAL )".to_string(),
            ],
            attribute_types: vec![],
            ldap_syntaxes: vec![],
        }
    }

    fn strings(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn structural_class_picks_the_most_specific_structural() {
        let m = SchemaModel::from_raw(&structural_raw());
        assert!(m.is_structural("inetorgperson"));
        assert!(!m.is_structural("posixAccount"));
        assert!(!m.is_structural("top"));
        assert!(m.superclasses("inetOrgPerson").contains("person"));
        assert_eq!(
            m.structural_class(&strings(&[
                "top",
                "person",
                "organizationalPerson",
                "inetOrgPerson",
                "posixAccount"
            ])),
            Some("inetOrgPerson".to_string())
        );
        // Server spelling differs: the schema's primary name is returned.
        assert_eq!(
            m.structural_class(&strings(&["INETORGPERSON", "person"])),
            Some("inetOrgPerson".to_string())
        );
        assert_eq!(m.structural_class(&strings(&["posixAccount"])), None);
        // Two unrelated structural classes: the first in entry order wins.
        assert_eq!(
            m.structural_class(&strings(&["groupOfNames", "person"])),
            Some("groupOfNames".to_string())
        );
    }

    #[test]
    fn unrelated_structurals_flags_a_second_structural_chain() {
        let m = SchemaModel::from_raw(&structural_raw());
        // One chain (plus an auxiliary): fine.
        assert_eq!(
            m.unrelated_structurals(&strings(&[
                "top",
                "person",
                "organizationalPerson",
                "inetOrgPerson",
                "posixAccount"
            ])),
            None
        );
        assert_eq!(m.unrelated_structurals(&strings(&["top"])), None);
        // A second, unrelated structural class is reported in entry order.
        assert_eq!(
            m.unrelated_structurals(&strings(&["top", "inetOrgPerson", "groupOfNames"])),
            Some(("inetOrgPerson".to_string(), "groupOfNames".to_string()))
        );
    }
}
