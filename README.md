# Negative Vibes

A GNOME application for scanning colour and black-and-white negatives and slides on
any film-capable scanner that [SANE](http://www.sane-project.org/) supports.

The scan is kept exactly as the scanner delivered it (16-bit, linear, with the infrared
plane when the scanner has one). Everything else is a stack of settings applied on top, so
you can change your mind about the look at any time and export again.

## What this fork adds

This is a fork of [cschalle/negative-vibes](https://github.com/cschalle/negative-vibes), worked on
with 35 mm Kodachrome slides and an OpticFilm 8200i. To install it, use [Nix](#nix) or
[build it](#building): the Flatpak is the original project's and does not have these changes.

**Kodachrome colour**

- **Cast Removal** corrects Kodachrome's blue cast by evening out the contrast of its three dyes.
  A white balance alone leaves most of the cast in place.
- **Measure Film Colour…** measures the correction from your own slides, three or more of one
  film, instead of using the built-in values.
- **Fit Colour Curve…** is for a roll whose dark slides stay yellow or green while the light ones
  look right. **Automatic** fits it without any clicks: it takes the commonest colour at each
  darkness as grey, and checks the result on the brightest whites. If they disagree, as on a roll
  of blue skies and coloured walls, it says so and keeps the built-in correction. It works best
  with twelve or more scanned slides. You can also click grey things yourself. The curve is used
  for full scans, not for previews.
- **Restore Faded Colour** is automatic on new rolls. It measures fading from the film's own black
  over five or more slides, instead of adding the same amount to every film.
- **Balance Light and Dark Areas** (on the Detail page) helps a slide that has both deep shade and
  bright sun, such as a doorway seen from a dark passage. It is on for new rolls, acts only on slides
  with that much contrast and leaves the others as they are. On an older roll, turn it on yourself.
- A bar over the picture offers a correction when a slide looks as if it needs one. Nothing changes
  until you accept it.

**Rolls and export**

- A roll reopens as you left it, with the look it was saved with, also in later versions. The last
  roll opens at start.
- The sidebar shows each frame as scanned beside the corrected picture. Click either to see it
  large.
- Exports go to an `exported` folder inside the roll, unless you choose another. Deleting the
  roll's folder therefore deletes its exports too.
- The export window shows only the settings that apply to the format, has presets for a lossless
  archive as TIF or PNG, and can replace a frame's previous export instead of adding "(2)".
- A roll's folder can be renamed or moved in a file manager, even while the roll is open.
- Every new roll contains an `AGENT.md` that explains its files, its settings and its colour
  correction to a person or an AI agent.
- TIFF files carry the date, caption, scanner and place as EXIF as well as XMP. JPEG, PNG and TIFF
  files name the author and copyright, accented letters are kept, and Kodachrome is filled in as
  the film.

**Scanning**

- Infrared is recorded for every film except black and white negatives. It finds dust on colour
  negatives and E-6 slides. Kodachrome's dyes block infrared, so there it is only kept with the
  scan.
- The holder is no longer mistaken for part of a contrasty slide, which used to crop the picture.
- [Pull request #5](https://github.com/cschalle/negative-vibes/pull/5) by Borja Balsera is merged:
  infrared on the original 8200i, editing while scanning, metadata per frame, Immich, the photo
  and dust mask export, and the Spanish and Catalan translations.

**Nix:** a [flake](#nix) with a package, a Home Manager module, an overlay and a development shell.

[DESIGN.md](DESIGN.md) explains how the colour corrections work and how they were measured.

## Working with a roll

Use **Ctrl+N** to save the current roll and start an empty one. Rename it with the pencil in the sidebar. **Ctrl+O** reopens a saved `.nvroll` folder.

Select frames with Ctrl or Shift and right-click to rotate, copy adjustments, edit metadata or export. You can edit previous pictures while the next frame scans. **Ctrl+I** opens metadata for the roll or selection. Partial dates are preserved in XMP. You can keep places private or omit all locations from one export.

The interface and help are available in English, Spanish and Catalan. Change the language in Preferences and restart.

![Editing two selected frames in Catalan](screenshots/seleccio-ca.png)

## Scanner support

The standard Flatpak includes both the [dedicated GL128 backend](https://github.com/cschalle/OpticFilm8200i-sane) and Genesys. **Choose Scanner** lists the reported resolutions and infrared capability. On a manual holder, advance the film only when prompted.

- Original Plustek OpticFilm 8200i (USB `07b3:130d`). Genesys can expose two transparency sources. When available, the app requests a separate grey infrared pass and reapplies resolution, depth and crop. A physical GL845 with SANE 1.4.0 reported 16 bits, 900/1800/3600/7200 dpi, a 36.33 × 25 mm window and separate infrared. We verified the source change with a simulator. Optical registration still needs checking with film.
- Newer revision (USB `07b3:1825`). The existing `plustek8200i` driver delivers colour and infrared as successive frames. Where both backends claim the same USB address the dedicated backend takes precedence.
- Other SANE devices use their advertised options and `data/devices.toml`. Software dust removal is available without an infrared channel.

## Earlier screenshots

![The main window on first start: film type in the header bar and as toggles, with the Scan a Roll guide docked on the right](screenshots/main_screen_on_opening.png)

*First start. Film type is one click away in the header bar (and as toggles on the empty
page), and the Scan a Roll guide sits beside the picture instead of in a window of its own.*

![A scanned colour negative developed into a positive in the main window](screenshots/previewofphoto.png)

*A colour negative previewed and converted to a positive, with the tools for frame, film base,
black, grey and white points, dust protection and healing along the bottom.*

![The page shown when no scanner has been allowed yet, leading with Choose Scanner](screenshots/choose-scanner.png)

*With the scanner portal the application sees only the scanners you have allowed, so an empty
list means "none chosen yet" and the page leads with Choose Scanner… Opening raw scans and rolls
is offered below it, because neither needs a scanner.*

<p align="center">
  <img src="screenshots/calibrate-it8.png" alt="The IT8 calibration dialog after building a profile: the scan of the target, its batch code, and the result" width="48%">
</p>

*Calibrating the scanner with an IT8 slide: the scan of the slide in the scanner, the batch code
read off it and typed in, and the result ("A good fit", average error 2.8 ΔE). See
[Calibrating the scanner](#calibrating-the-scanner-it8).*

<p>
  <img src="screenshots/preferences.png" alt="Preferences, General page" width="32%">
  <img src="screenshots/preferences-outputformat1.png" alt="Preferences, Output page with TIFF selected" width="32%">
  <img src="screenshots/preferences-outputformat2.png" alt="Preferences, Output page with DNG selected" width="32%">
</p>

*Preferences: general behaviour, and output format (TIFF here, or DNG for the raw scan), file
naming, folder, colour space and embedded profile and metadata.*

## Features

- **Scanning:** preview, per-frame scan areas, Scan All with manual-advance prompts, Scan Raw
  Only, multi-sample and multi-exposure, infrared capture, cancel at any time. The app reads
  what the scanner can do instead of assuming a model (`data/devices.toml` adds what SANE
  cannot report).
- **Scanner buttons:** a scanner that reports its front-panel buttons to SANE can drive the
  app with them. On the OpticFilm 8200i, QuickScan scans and IntelliScan previews. The
  buttons are watched only while the window is active, so the scanner stays available to
  other programs the rest of the time.
- **Rolls and frames:** settings for the whole roll with per-frame overrides, frame detection,
  resizable crop rectangles, rotate/flip, fine straighten, keep/reject, per-frame undo.
- **Negative conversion:** density-space inversion with film base, dye crosstalk and colour
  cast correction, roll analysis, and a film profile library with a profile builder.
- **Tone and colour:** levels, curves, pipettes, colour wheel, selective colour, IT8
  calibration (through ArgyllCMS), colour-to-grey.
- **Kodachrome:** cast correction with built-in values, or measured or fitted on your own roll.
- **Cleaning and detail:** infrared dust removal, software dust removal, brush masks, unsharp
  mask, noise reduction, local contrast, a 1:1 loupe.
- **Output:** TIFF, JPEG, PNG, DNG, HDR RAW and HDRi RAW; ICC profiles; XMP/IPTC metadata and
  an EXIF capture date; naming templates; an export queue.
- **Immich** supports sending a copy to a library or album with optional metadata, including a separate location override for each batch.
- **Google Photos:** optional upload of each exported picture, into an album per roll (see below).

Help pages are in `help/` (open them with F1 in the app, or `yelp help/C`).

## Installing

For this fork, with the changes listed [above](#what-this-fork-adds), use [Nix](#nix) or
[build it yourself](#building).

### Flatpak (the original project)

This Flatpak is built from the original project's `main`, without this fork's changes.

```sh
# Once: add Flathub, where the GNOME runtime comes from
flatpak remote-add --if-not-exists --user flathub https://dl.flathub.org/repo/flathub.flatpakrepo

# Download and install the latest build
curl -LO https://github.com/cschalle/negative-vibes/releases/latest/download/negative-vibes.flatpak
flatpak install --user negative-vibes.flatpak

flatpak run io.github.cschalle.NegativeVibes
```

To update, download the bundle again and run the same `flatpak install` command. The Flatpak
is rebuilt whenever the program changes (not for edits to the documentation or screenshots), and
every build of `main` replaces the bundle on the
[latest release](https://github.com/cschalle/negative-vibes/releases/latest).
Builds from other branches and pull requests are available as workflow artifacts on the
[Actions](https://github.com/cschalle/negative-vibes/actions/workflows/flatpak.yml) page.

The release also has `negative-vibes-portal.flatpak`, which scans through the proposed
[scanner portal](https://github.com/cschalle/flatpak-scanner-portal) and is given no access to USB
devices. It only works on a system with that portal installed. It installs next to the other
one:

```sh
flatpak install --user negative-vibes-portal.flatpak
flatpak run io.github.cschalle.NegativeVibes.Devel//portal
```

### Nix

The repository is a flake for `x86_64-linux` and `aarch64-linux` (only the first has been tried).
Flakes have to be enabled: `experimental-features = nix-command flakes`.

**Run it without installing.** The first time, Nix compiles the app, which takes a while.

```sh
nix run github:Emmanuel-R8/negative-vibes
nix run                                       # the same, in a checkout
```

**Install it for your user**, without Home Manager:

```sh
nix profile install github:Emmanuel-R8/negative-vibes
```

**Home Manager.** Add the flake to your inputs, and its module to your configuration:

```nix
{
  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    home-manager = {
      url = "github:nix-community/home-manager";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    negative-vibes = {
      url = "github:Emmanuel-R8/negative-vibes";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs = { nixpkgs, home-manager, negative-vibes, ... }: {
    homeConfigurations.you = home-manager.lib.homeManagerConfiguration {
      pkgs = nixpkgs.legacyPackages.x86_64-linux;
      modules = [
        ./home.nix
        negative-vibes.homeModules.default
        { programs.negative-vibes.enable = true; }
      ];
    };
  };
}
```

| Option | Default | What |
|---|---|---|
| `programs.negative-vibes.enable` | `false` | Install the app |
| `programs.negative-vibes.package` | built from this flake with your nixpkgs | Use another build |
| `programs.negative-vibes.help` | `true` | Also install Yelp, which shows the help (F1) |

To get a newer version, run `nix flake update negative-vibes` and switch again.

**Overlay.** `overlays.default` adds `pkgs.negative-vibes`.

**The scanner driver** is part of the system, not of this package. On NixOS:

```nix
hardware.sane.enable = true;
users.users.you.extraGroups = [ "scanner" ];
```

The newer OpticFilm 8200i (USB `07b3:1825`) also needs the
[dedicated backend](https://github.com/cschalle/OpticFilm8200i-sane), packaged and listed in
`hardware.sane.extraBackends`. This flake does not provide it.

**Development.** `nix develop` opens a shell with Rust and every library the app needs; then
`cargo run --bin negative-vibes` and `cargo test --workspace`.

## Building

Requirements:

- Rust 1.88 or newer (the code uses edition 2024 and let chains), and Meson 1.4 or newer;
- GTK 4.14 and libadwaita 1.4 or newer, with their development files;
- the SANE development files (`sane-backends-devel` on Fedora, `libsane-dev` on Debian and
  Ubuntu), because the app links libsane;
- the gettext tools (Meson's translation support needs them).

Optional at run time: Yelp for the help (F1) and ArgyllCMS for IT8 calibration (the Flatpak builds and bundles its own copy). There is no
Blueprint or lcms2 dependency, and no libclang: the libsane bindings are checked in.
`cargo test --workspace` needs only Rust, GTK, libadwaita and the SANE headers; Meson is for the
installed build.

```sh
meson setup _build
ninja -C _build
./run-devel.sh            # runs the development build from Cargo
cargo test --workspace    # headless tests for every crate
```

To build the Flatpak yourself:

```sh
flatpak-builder --user --install --force-clean build-flatpak build-aux/io.github.cschalle.NegativeVibes.json
```

`build-aux/` also has a development manifest (`*.Devel.json`); `build-aux/flathub/` has the one
for a Flathub release (see the notes there).

## Immich

Enter the server address including its reverse proxy prefix, if any. The optional trailing `/api` is accepted. Use HTTPS. Plain HTTP needs explicit consent for that server. Redirects are disabled. Log in with your Immich email and password, an API key, or a session token. A password is exchanged for a token and never saved. When requested, the system keyring stores the API key or session token for this server. Select **Saved sign-in** to reuse it.

The client checks the server version and current user. Grant the key access to the current user, uploads and album listing. Creating, editing and adding to albums or updating asset details requires the matching permissions. See the [Immich API reference](https://api.immich.app/). You can create an album, choose a destination or edit an existing album name and description. The local export is always kept. Existing assets keep their metadata unless you opt in to updates. A retry in the same session reuses the received asset ID after an album or metadata failure.

Only a complete date is sent as a timeline date. A missing time is represented as local noon. Partial dates are carried in XMP and the description. An Immich server may use the scan date on its timeline. Location privacy covers structured fields. Check filenames, album titles and free text separately. See [data handling](docs/privacy.md).

## Google Photos

Exports can be sent to Google Photos as they are written (Export dialog, or the *Google Photos*
preset; sign in under Preferences). The app asks only for the add-only scope
(`photoslibrary.appendonly`), keeps the refresh token in the system keyring, and puts each roll in
an album it creates itself.

Sign-in needs a Google OAuth client of type *Desktop app* with the Photos Library API enabled.
Build with `NV_GOOGLE_CLIENT_ID` and `NV_GOOGLE_CLIENT_SECRET` set to bake yours in, or leave them
out and each user enters their own under Preferences > Google Photos. A client used by people other
than the Google Cloud project's test users has to pass Google's app verification first.

## Command line

`nv-cli` shares the scanning and processing code with the app: `scan`, `probe`, `render`,
`calibrate`, `profiles` and `film-colour`. Run `cargo run -p nv-cli -- --help`.

`film-colour` measures a Kodachrome film from a roll's scans and prints the options to give `render`.
`--auto` also fits the curve:

```sh
nv-cli film-colour --auto "My roll.nvroll/raw/"frame-??.tif
```

## Calibrating the scanner (IT8)

A scanner profile makes the colours of slides true to your scanner. It needs ArgyllCMS
(`scanin` and `colprof`), a physical IT8.7/1 slide target, and the file of measured values for
that target's batch. This project does not ship measured values: they belong to the target's
maker, and each batch differs.

- **Where to get a target and its data.** The one tested here is a 35 mm Kodak Ektachrome IT8.7/1
  slide from [GWB Colour Card](https://gwbcolourcard.uk/). The batch code (for ours, `T100926`)
  is printed on the slide, small, and shows up in a scan; the data files for all batches are in
  the ZIP linked under "IT8 Reference Files" on [gwbcolourcard.uk/it8.html](https://gwbcolourcard.uk/it8.html).
  Its chart layout is the standard one, so Argyll's own `it8.cht` works. Other makers' targets
  (Wolf Faust, Kodak Q-60) come with their own data file and work the same way.
- **The batch matters.** The ZIP holds one file per batch of targets, and they differ: on our slide,
  a profile built from any other Ektachrome batch was 7 to 16 ΔE away from the right one's data
  (the right one scored 1.5). So use the code printed on the slide. It is small; it shows up in a
  scan.
- **In the app:** open **Calibrate with IT8 Target…** in the main menu. With the slide in the
  scanner press **Scan Now** (or choose an earlier scan). Choose the data: the maker's ZIP is
  picked up from your Downloads folder when it is there, and **Get Data…** opens the maker's page.
  Read the batch code in the picture of the scan, type it in (case and spaces do not matter),
  and press **Build Profile**. **Most Likely** fills the field in with the batch whose grey scale
  best matches the scan; it was right on our slide, by a small margin, so check it against the
  printed code. The profile is applied to the open frame.
- **From the command line:**
  `nv-cli calibrate --scan it8.pnm --reference it8_data.zip --batch T100926 --name it8-T100926`
  (or a single `.txt` for `--reference`), then
  `nv-cli render --image-type positive --scanner-profile it8-T100926 slide.pnm`. Without `--batch`,
  a ZIP uses the batch with the closest grey scale and says so.
- **What to expect.** On the GWB Ektachrome slide above, scanned at 1200 dpi on an OpticFilm
  8200i, the profile averages ΔE 1.5 (CIEDE2000; 2.8 as ArgyllCMS's `colprof` reports it, in
  CIE76) over the 288 patches, and the full pipeline lands within an average ΔE76 of 4.2 of the
  data, against 13 without the profile. Deep shadows are limited by the scanner, not by the
  profile (DESIGN.md §7.6 has the details).

## Layout

| Path | What |
|---|---|
| `src/` | The GTK application |
| `crates/nv-sane`, `nv-device`, `nv-acquire` | SANE binding, capabilities, acquisition |
| `crates/nv-process`, `nv-film`, `nv-export` | Pipeline, film profiles, output |
| `crates/nv-store`, `nv-calibrate`, `nv-cli` | Roll storage, IT8 calibration, CLI |
| `DESIGN.md` | How the application works: architecture, scanner layer, pipeline, testing, status |
| `docs/` | The original design history; the scanner portal proposal and prototype |

## Contributing a film profile or a scanner

Scanner quirks go in `data/devices.toml` (the header describes each field). Film profiles are
single JSON files; build one with *Create Film Profile…* from a scan of unexposed film base
and a grey step wedge exposed on the same stock, and send the file.

## Licence

GPL-3.0-or-later.

The Flatpak also contains [ArgyllCMS](https://www.argyllcms.com/) 3.5.0 (`scanin` and `colprof`,
AGPL-3.0, with its licence text in `/app/share/licenses/argyllcms`), built from the maker's
source. The application runs them as separate programs and does not link them. Its source is
the ZIP named in `build-aux/modules/argyllcms.json`.
