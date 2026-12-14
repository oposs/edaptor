//! Pure helpers for **Copy** (#45): open a create form seeded from an existing
//! entry. The copy keeps the source's object classes and attribute values, and
//! leaves out what must differ on a new entry or is not the operator's to copy:
//!
//! * the RDN value (the operator types the new name);
//! * attributes whose profile default is not a plain literal — `{next:…}`
//!   autonumbers and detected ranges are allocated afresh, `{auto:…}` values
//!   (`sambaSID`) are recomputed, `{attr}` templates follow the new values;
//! * secrets (password fields) and fields the operator cannot edit (read-only
//!   or operational attributes such as `memberOf`, Samba hashes);
//! * fields the source's classes no longer allow (orphaned).
//!
//! Nothing is written until the operator saves the create form.

use std::collections::BTreeMap;

use crate::config::defaults::{DefaultValue, ProfileDefaults};
use crate::config::widget::WidgetKind;
use crate::config::EntryProfile;
use crate::schema::SchemaModel;
use crate::workflows::create::{apply_static_defaults, build_create_form, AllocRequest};
use crate::workflows::edit_form::{reorder_by_show, EditForm, FormMode};
use crate::workflows::form_model::is_meta_attr;

/// What a copy takes from the source entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopySource {
    /// The source entry's DN.
    pub dn: String,
    /// Attribute and value of the source's RDN (`cn` / `staff` for
    /// `cn=staff,ou=groups,…`).
    pub rdn_attr: String,
    pub rdn_value: String,
    /// The parent DN: the copy is created next to the source.
    pub container: String,
    /// The source's object classes, as the form shows them.
    pub object_classes: Vec<String>,
    /// The copyable values (attr → values), see the module docs.
    pub values: BTreeMap<String, Vec<String>>,
}

/// Collect what a copy of `form` takes. Refuses a create form (nothing saved
/// to copy yet), a form with unsaved edits (the copy would silently carry them
/// while the source keeps its old values), and an entry without a parent.
pub fn copy_source(form: &EditForm) -> Result<CopySource, String> {
    if !matches!(form.mode, FormMode::Edit) {
        return Err("Only a saved entry can be copied.".to_string());
    }
    if form.is_dirty() {
        return Err("Save or discard the changes before copying this entry.".to_string());
    }
    let (rdn, container) = form
        .dn
        .split_once(',')
        .ok_or_else(|| "The top entry of the directory cannot be copied.".to_string())?;
    let (rdn_attr, rdn_value) = rdn
        .split_once('=')
        .map(|(a, v)| (a.trim().to_string(), v.trim().to_string()))
        .ok_or_else(|| format!("Cannot read the name of {}.", form.dn))?;
    let object_classes = form
        .fields
        .iter()
        .find(|f| f.label.eq_ignore_ascii_case("objectClass"))
        .map(|f| f.values.clone())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| form.object_classes.clone());
    let values = form
        .fields
        .iter()
        .filter(|f| {
            !f.label.eq_ignore_ascii_case("objectClass")
                && !is_meta_attr(&f.label)
                && !f.orphaned
                && f.editable
                && !f.secret
                && !matches!(f.widget_binding, Some(WidgetKind::Readonly { .. }))
        })
        .map(|f| (f.label.clone(), f.current_values()))
        .filter(|(_, v)| !v.is_empty())
        .collect();
    Ok(CopySource {
        dn: form.dn.clone(),
        rdn_attr,
        rdn_value,
        container: container.to_string(),
        object_classes,
        values,
    })
}

/// The profile a copy's create form runs under: `base` (the profile the source
/// matches, if any) with the source's RDN attribute, and with no object classes
/// and no `search_base`, so this extra entry in the profile list never matches
/// an entry or a container (lookups skip profiles without either). Without
/// `base` the copy has no defaults, widgets or companion of its own; widget
/// bindings still follow the form's classes.
pub fn copy_profile(base: Option<&EntryProfile>, src: &CopySource) -> EntryProfile {
    let mut p = base.cloned().unwrap_or_default();
    if p.name.is_empty() {
        p.name = "copy".to_string();
    }
    p.rdn_attr = src.rdn_attr.clone();
    p.object_classes = Vec::new();
    p.search_base = String::new();
    p
}

/// Whether `attr` has a profile default the copy must not override: anything but
/// a plain literal (see the module docs).
fn has_derived_default(d: &ProfileDefaults, attr: &str) -> bool {
    d.entries
        .iter()
        .any(|(k, v)| k.eq_ignore_ascii_case(attr) && !matches!(v, DefaultValue::Literal(_)))
}

/// Build the create form for a copy of `src` under `profile` (from
/// [`copy_profile`]), at index `profile_idx` of the profile list. Returns the
/// form and the autonumber requests that still need a directory scan. Pure.
pub fn build_copy_form(
    schema: &SchemaModel,
    profile: &EntryProfile,
    profile_idx: usize,
    src: &CopySource,
) -> (EditForm, Vec<AllocRequest>) {
    let (mut form, _) = build_create_form(schema, profile, profile_idx, &src.container);

    // The source's classes, "top" first, then regenerate the fields for them.
    let mut ocs: Vec<String> = vec!["top".to_string()];
    for c in &src.object_classes {
        if !ocs.iter().any(|x| x.eq_ignore_ascii_case(c)) {
            ocs.push(c.clone());
        }
    }
    if let Some(f) = form
        .fields
        .iter_mut()
        .find(|f| f.label.eq_ignore_ascii_case("objectClass"))
    {
        f.values = ocs.clone();
    }
    form.object_classes = ocs;
    form.sync_schema_fields(schema);
    reorder_by_show(&mut form, &profile.show);

    // Start every field empty (the defaults `build_create_form` applied were
    // for its provisional class set), then copy the source values in.
    for f in form
        .fields
        .iter_mut()
        .filter(|f| !f.label.eq_ignore_ascii_case("objectClass"))
    {
        f.values.clear();
        if has_derived_default(&profile.defaults, &f.label)
            || schema.is_readonly_attr(&f.label)
            || schema.is_operational_attr(&f.label)
        {
            continue;
        }
        let Some((_, vs)) = src
            .values
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(&f.label))
        else {
            continue;
        };
        f.values = if f.label.eq_ignore_ascii_case(&src.rdn_attr) {
            vs.iter()
                .filter(|v| v.trim() != src.rdn_value)
                .cloned()
                .collect()
        } else {
            vs.clone()
        };
    }

    // Defaults for whatever is still empty. Templates are left to the form's
    // live-template pass, so they keep following their inputs.
    let mut defaults = profile.defaults.clone();
    defaults
        .entries
        .retain(|_, v| !matches!(v, DefaultValue::Template(_)));
    let mut attrs: BTreeMap<String, Vec<String>> = form
        .fields
        .iter()
        .map(|f| (f.label.clone(), f.values.clone()))
        .collect();
    let autonum = apply_static_defaults(&defaults, &mut attrs);
    for f in &mut form.fields {
        if f.values.is_empty() {
            if let Some(v) = attrs.get(&f.label) {
                if !v.is_empty() {
                    f.values = v.clone();
                }
            }
        }
    }
    (form, autonum)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::defaults::parse_default_value;
    use crate::ldap::worker::{LdapEntry, RawSubschema};
    use crate::workflows::create::AllocRequest;
    use crate::workflows::edit_form::build_edit_form;
    use crate::workflows::form_model::build_form_model;

    fn schema() -> SchemaModel {
        let raw = RawSubschema {
            object_classes: vec![
                "( 2.5.6.0 NAME 'top' ABSTRACT MUST objectClass )".to_string(),
                "( 1.3.6.1.1.1.2.2 NAME 'posixGroup' SUP top STRUCTURAL \
                  MUST ( cn $ gidNumber ) MAY ( description $ memberUid $ businessCategory ) )"
                    .to_string(),
                "( 1.3.6.1.4.1.99999.2.1 NAME 'extraAux' SUP top AUXILIARY MAY mail )".to_string(),
            ],
            attribute_types: vec![
                "( 2.5.4.3 NAME 'cn' SYNTAX 1.3.6.1.4.1.1466.115.121.1.15 )".to_string(),
                "( 1.3.6.1.1.1.1.1 NAME 'gidNumber' SYNTAX 1.3.6.1.4.1.1466.115.121.1.27 \
                  SINGLE-VALUE )"
                    .to_string(),
                "( 2.5.4.13 NAME 'description' SYNTAX 1.3.6.1.4.1.1466.115.121.1.15 )".to_string(),
                "( 1.3.6.1.1.1.1.12 NAME 'memberUid' SYNTAX 1.3.6.1.4.1.1466.115.121.1.26 )"
                    .to_string(),
                "( 2.5.4.15 NAME 'businessCategory' SYNTAX 1.3.6.1.4.1.1466.115.121.1.15 )"
                    .to_string(),
                "( 0.9.2342.19200300.100.1.3 NAME 'mail' SYNTAX 1.3.6.1.4.1.1466.115.121.1.26 )"
                    .to_string(),
            ],
            ldap_syntaxes: vec![],
        };
        SchemaModel::from_raw(&raw)
    }

    fn group_profile() -> EntryProfile {
        let mut p = crate::workflows::test_fixtures::bare_profile("group");
        p.object_classes = vec!["posixGroup".into()];
        p.rdn_attr = "cn".into();
        p.search_base = "ou=groups,dc=example,dc=org".into();
        p.show = vec!["cn".into(), "gidNumber".into()];
        p.defaults.entries.insert(
            "gidNumber".into(),
            parse_default_value("{next:5000-5999}").unwrap(),
        );
        p.defaults.entries.insert(
            "businessCategory".into(),
            parse_default_value("staff").unwrap(),
        );
        p.defaults.entries.insert(
            "description".into(),
            parse_default_value("Group {cn}").unwrap(),
        );
        p
    }

    /// An edit-mode form for `cn=staff,ou=groups,dc=example,dc=org`.
    fn source_form(extra: &[(&str, &[&str])]) -> EditForm {
        let mut attrs: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut put = |k: &str, v: &[&str]| {
            attrs.insert(k.to_string(), v.iter().map(|s| s.to_string()).collect());
        };
        put("objectClass", &["top", "posixGroup", "extraAux"]);
        put("cn", &["staff"]);
        put("gidNumber", &["5001"]);
        put("description", &["All staff"]);
        put("memberUid", &["alice", "bob"]);
        put("mail", &["staff@example.org"]);
        for (k, v) in extra {
            put(k, v);
        }
        let entry = LdapEntry {
            dn: "cn=staff,ou=groups,dc=example,dc=org".into(),
            attrs,
            bin_attrs: BTreeMap::new(),
        };
        let s = schema();
        let model = build_form_model(&s, &["top", "posixGroup", "extraAux"], &entry, &[]);
        let mut form = build_edit_form(&model, &s, false);
        form.object_classes = vec!["top".into(), "posixGroup".into(), "extraAux".into()];
        form
    }

    fn values<'a>(form: &'a EditForm, attr: &str) -> &'a [String] {
        form.fields
            .iter()
            .find(|f| f.label.eq_ignore_ascii_case(attr))
            .map(|f| f.values.as_slice())
            .unwrap_or_else(|| panic!("no field {attr}"))
    }

    #[test]
    fn copy_source_reads_name_container_classes_and_values() {
        let src = copy_source(&source_form(&[])).unwrap();
        assert_eq!(src.rdn_attr, "cn");
        assert_eq!(src.rdn_value, "staff");
        assert_eq!(src.container, "ou=groups,dc=example,dc=org");
        assert!(src
            .object_classes
            .iter()
            .any(|c| c.eq_ignore_ascii_case("extraAux")));
        assert_eq!(
            src.values.get("memberUid"),
            Some(&vec!["alice".to_string(), "bob".to_string()])
        );
        assert!(!src.values.contains_key("objectClass"));
    }

    #[test]
    fn copy_source_refuses_unsaved_edits_and_create_forms() {
        let mut form = source_form(&[]);
        let i = form
            .fields
            .iter()
            .position(|f| f.label == "description")
            .unwrap();
        form.fields[i].values = vec!["changed".into()];
        assert!(copy_source(&form).unwrap_err().contains("Save or discard"));

        let mut form = source_form(&[]);
        form.mode = FormMode::Create {
            profile_idx: 0,
            container: "ou=groups,dc=example,dc=org".into(),
        };
        assert!(copy_source(&form).unwrap_err().contains("saved entry"));
    }

    #[test]
    fn copy_form_keeps_values_and_classes_but_not_name_or_numbers() {
        let s = schema();
        let src = copy_source(&source_form(&[])).unwrap();
        let profile = copy_profile(Some(&group_profile()), &src);
        let (form, autonum) = build_copy_form(&s, &profile, 7, &src);

        assert!(matches!(
            &form.mode,
            FormMode::Create { profile_idx: 7, container }
                if container == "ou=groups,dc=example,dc=org"
        ));
        // The extra auxiliary class and its attribute come along.
        assert_eq!(
            values(&form, "objectClass"),
            ["top", "posixGroup", "extraAux"]
        );
        assert_eq!(values(&form, "mail"), ["staff@example.org"]);
        // Members are the main point of a group copy.
        assert_eq!(values(&form, "memberUid"), ["alice", "bob"]);
        // The name is for the operator to type.
        assert!(values(&form, "cn").is_empty());
        // The number is allocated afresh, not copied.
        assert!(values(&form, "gidNumber").is_empty());
        assert_eq!(
            autonum,
            vec![AllocRequest::Range {
                attr: "gidNumber".into(),
                min: 5000,
                max: 5999
            }]
        );
        // A templated default is left to the live-template pass, not copied.
        assert!(values(&form, "description").is_empty());
        // A literal default fills a field the source did not have.
        assert_eq!(values(&form, "businessCategory"), ["staff"]);
    }

    #[test]
    fn copy_form_prefers_the_source_value_over_a_literal_default() {
        let s = schema();
        let src = copy_source(&source_form(&[("businessCategory", &["admins"])])).unwrap();
        let profile = copy_profile(Some(&group_profile()), &src);
        let (form, _) = build_copy_form(&s, &profile, 0, &src);
        assert_eq!(values(&form, "businessCategory"), ["admins"]);
    }

    #[test]
    fn copy_form_keeps_the_other_values_of_a_multi_valued_name() {
        let s = schema();
        let src = copy_source(&source_form(&[("cn", &["staff", "Staff group"])])).unwrap();
        let profile = copy_profile(None, &src);
        let (form, autonum) = build_copy_form(&s, &profile, 0, &src);
        assert_eq!(values(&form, "cn"), ["Staff group"]);
        // Without a profile nothing is derived: the number is copied as is.
        assert_eq!(values(&form, "gidNumber"), ["5001"]);
        assert!(autonum.is_empty());
    }

    #[test]
    fn copy_profile_never_matches_an_entry_or_a_container() {
        let src = copy_source(&source_form(&[])).unwrap();
        let p = copy_profile(Some(&group_profile()), &src);
        assert!(p.object_classes.is_empty());
        assert!(p.search_base.is_empty());
        assert_eq!(p.rdn_attr, "cn");
        assert_eq!(p.name, "group");
        assert_eq!(copy_profile(None, &src).name, "copy");
    }
}
