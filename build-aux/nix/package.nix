# The application, built with Cargo alone; postInstall does the rest of what
# Meson installs. It links nixpkgs' libsane, which on NixOS loads the scanner
# drivers chosen with `hardware.sane`.
{
  lib,
  rustPlatform,
  pkg-config,
  glib,
  gtk4,
  libadwaita,
  sane-backends,
  argyllcms,
  wrapGAppsHook4,
}:
let
  appId = "io.github.cschalle.NegativeVibes";
  root = ../..;
in
rustPlatform.buildRustPackage {
  pname = "negative-vibes";
  inherit ((lib.importTOML (root + "/Cargo.toml")).workspace.package) version;

  # Only what the build reads, so that editing a document does not rebuild it.
  src = lib.fileset.toSource {
    inherit root;
    fileset = lib.fileset.unions [
      (root + "/Cargo.toml")
      (root + "/Cargo.lock")
      (root + "/src")
      (root + "/crates")
      (root + "/data")
      (root + "/help")
      (root + "/po")
    ];
  };
  cargoLock.lockFile = root + "/Cargo.lock";

  cargoBuildFlags = [
    "--package"
    "negative-vibes"
  ];
  # The tests need fixtures and a display; CI and `nix develop` run them.
  doCheck = false;

  # Compiled in by src/build.rs.
  env = {
    APP_ID = appId;
    PKGDATADIR = "${placeholder "out"}/share/negative-vibes";
  };

  nativeBuildInputs = [
    pkg-config
    glib
    wrapGAppsHook4
  ];
  buildInputs = [
    glib
    gtk4
    libadwaita
    sane-backends
  ];

  # The app looks for Argyll's IT8 chart files in /usr only.
  postPatch = ''
    substituteInPlace crates/nv-calibrate/src/lib.rs \
      --replace-fail /usr/share/argyllcms/ref ${argyllcms}/share/argyllcms
  '';

  postInstall = ''
    install -d $out/share/applications $out/share/metainfo
    substitute data/${appId}.desktop.in $out/share/applications/${appId}.desktop \
      --replace-fail @APP_ID@ ${appId}
    substitute data/${appId}.metainfo.xml.in $out/share/metainfo/${appId}.metainfo.xml \
      --replace-fail @APP_ID@ ${appId}
    install -Dm644 data/${appId}.gschema.xml -t $out/share/glib-2.0/schemas
    glib-compile-schemas $out/share/glib-2.0/schemas
    install -Dm644 data/devices.toml -t $out/share/negative-vibes
    install -Dm644 data/icons/hicolor/scalable/apps/${appId}.svg \
      -t $out/share/icons/hicolor/scalable/apps
    for locale in C ca es; do
      install -Dm644 help/$locale/*.page -t $out/share/help/$locale/negative-vibes
    done
  '';

  # colprof and scanin, used for IT8 calibration.
  preFixup = ''
    gappsWrapperArgs+=(--suffix PATH : ${lib.makeBinPath [ argyllcms ]})
  '';

  meta = {
    description = "GNOME application for scanning photo negatives and slides";
    homepage = "https://github.com/cschalle/negative-vibes";
    license = lib.licenses.gpl3Plus;
    mainProgram = "negative-vibes";
    platforms = lib.platforms.linux;
  };
}
