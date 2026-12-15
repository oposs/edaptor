# Homebrew formula for edaptor. This repository is its own tap.
#
# The release build rewrites the version line, the four sha256 lines by their
# marker comments and the bottle block between the BOTTLE markers. Keep the
# markers, and keep each url line directly above its sha256 line.
class Edaptor < Formula
  desc "Schema-driven terminal editor for OpenLDAP directories"
  homepage "https://github.com/oposs/edaptor"
  version "1.10.0"
  license "MIT"

  # BOTTLE-START
  bottle do
    root_url "https://github.com/oposs/edaptor/releases/download/v1.10.0"
    sha256 cellar: :any_skip_relocation, arm64_big_sur: "48ae8cc68940b24204360aaf7871350b15cf0b64a9d5dc219239286f8441e0b0"
  end
  # BOTTLE-END

  on_macos do
    on_arm do
      url "https://github.com/oposs/edaptor/releases/download/v#{version}/edaptor-#{version}-aarch64-apple-darwin.tar.gz"
      sha256 "f1fe6491cfd60b3c843d7c640b7ae8cf800da391bffa0e19ebe5e3f179646a0c" # mac-arm
    end
    on_intel do
      url "https://github.com/oposs/edaptor/releases/download/v#{version}/edaptor-#{version}-x86_64-apple-darwin.tar.gz"
      sha256 "82a956b91450ee4b4ab9f36359682d3a83237d865be5fdd5909927479b8339d8" # mac-x86
    end
  end

  on_linux do
    on_intel do
      url "https://github.com/oposs/edaptor/releases/download/v#{version}/edaptor-#{version}-x86_64-unknown-linux-musl.tar.gz"
      sha256 "f73192fc3a7aa1cbb9351e37746ebb72ac864de4ebdf04ab2a001b9efc32a9e7" # linux-x86
    end
    on_arm do
      url "https://github.com/oposs/edaptor/releases/download/v#{version}/edaptor-#{version}-aarch64-unknown-linux-musl.tar.gz"
      sha256 "6dc30c7510a726e3229cb8c81f71aa71b095d71a7d1ea0e9d769063301cfc0ac" # linux-arm
    end
  end

  def install
    bin.install "edaptor"
    Dir["man/*.[1-9]"].each { |page| (man/"man#{page[-1]}").install page }
    pkgshare.install "examples"
  end

  def caveats
    <<~EOS
      edaptor reads its configuration from ~/.config/edaptor/*.toml or
      /etc/edaptor/*.toml, or from the file named with --config.
      An annotated example is in:
        #{opt_pkgshare}/examples/config.toml
    EOS
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/edaptor --version")
  end
end
