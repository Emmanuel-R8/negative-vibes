# `nix develop`: the package's libraries and the Rust tools.
{
  mkShell,
  negative-vibes,
  rustc,
  cargo,
  clippy,
  rustfmt,
  rust-analyzer,
  rustPlatform,
  gettext,
}:
mkShell {
  inputsFrom = [ negative-vibes ];
  packages = [
    rustc
    cargo
    clippy
    rustfmt
    rust-analyzer
    gettext
  ];

  RUST_SRC_PATH = rustPlatform.rustLibSrc;
  # Keeps a build from the tree apart from the installed application. The data
  # folder is not set: src/build.rs then takes the one in the source tree.
  APP_ID = "io.github.cschalle.NegativeVibes.Devel";

  # The package is wrapped with these; a cargo build is not, and GTK aborts
  # when a file dialog opens without its schemas.
  shellHook = ''
    export XDG_DATA_DIRS="$GSETTINGS_SCHEMAS_PATH:$XDG_DATA_DIRS"
  '';
}
