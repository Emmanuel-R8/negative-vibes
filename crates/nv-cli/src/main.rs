mod buttons;
mod calibrate;
mod film_colour;
mod probe;
mod profiles;
mod render;
mod scan;

use clap::{Parser, Subcommand};
use nv_process::params::ImageType;

// Scanning and rendering must agree, including aliases. A typo must never
// silently select colour negative and enable the infrared lamp.
fn parse_image_type(value: &str) -> Result<ImageType, String> {
    match value {
        "colour-negative" | "color-negative" | "negative" => Ok(ImageType::ColourNegative),
        "bw-negative" | "bw" | "grey" | "gray" => Ok(ImageType::BwNegative),
        "positive" | "slide" | "reversal" => Ok(ImageType::Positive),
        "kodachrome" => Ok(ImageType::Kodachrome),
        _ => Err(format!("Unknown film type '{value}'. Choose colour-negative, bw-negative, positive or kodachrome.")),
    }
}

#[derive(Parser)]
#[command(name = "nv-cli", about = "Negative Vibes headless scanner tool")]
struct Cli {
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// List all SANE devices and their capabilities.
    Probe(probe::ProbeArgs),
    /// Print the presses of the buttons on the scanner (through the scanner portal).
    Buttons(buttons::ButtonsArgs),
    /// Scan a single frame and write raw PNM to disk.
    Scan(scan::ScanArgs),
    /// Run a raw PNM file through the nv-process pipeline and save a rendered PPM.
    Render(render::RenderArgs),
    /// Build a scanner input profile from a scan of an IT8 target (needs ArgyllCMS).
    Calibrate(calibrate::CalibrateArgs),
    /// List the scanner profiles built so far, to pass as `--scanner-profile`.
    Profiles,
    /// Measure a Kodachrome film's colour cast from a group of its slides.
    FilmColour(film_colour::FilmColourArgs),
}

fn main() {
    let cli = Cli::parse();
    let result = match cli.command {
        Cmd::Probe(args) => probe::run(args),
        Cmd::Buttons(args) => buttons::run(args),
        Cmd::Scan(args) => scan::run(args),
        Cmd::Render(args) => render::run(args),
        Cmd::Calibrate(args) => calibrate::run(args),
        Cmd::Profiles => profiles::run(),
        Cmd::FilmColour(args) => film_colour::run(args),
    };
    if let Err(e) = result {
        eprintln!("nv-cli: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_film_but_black_and_white_can_request_infrared() {
        for kind in ["bw-negative", "bw", "grey", "gray"] {
            let Cmd::Scan(args) = Cli::try_parse_from(["nv-cli", "scan", "--ir", "--image-type", kind]).unwrap().command else { unreachable!() };
            assert!(!args.capture_infrared());
        }
        for kind in ["colour-negative", "slide", "reversal", "positive", "kodachrome"] {
            let Cmd::Scan(args) = Cli::try_parse_from(["nv-cli", "scan", "--ir", "--image-type", kind]).unwrap().command else { unreachable!() };
            assert!(args.capture_infrared(), "{kind}");
        }
        assert!(Cli::try_parse_from(["nv-cli", "scan", "--ir", "--image-type", "bw-negatve"]).is_err());
    }

    #[test]
    fn render_takes_a_film_density_pair() {
        let Cmd::Render(args) = Cli::try_parse_from(["nv-cli", "render", "frame.pnm", "--film-density", "0.875,0.697"]).unwrap().command else { unreachable!() };
        assert_eq!(args.film_density.as_deref(), Some("0.875,0.697"));
    }

    #[test]
    fn render_takes_a_film_curve() {
        let Cmd::Render(args) = Cli::try_parse_from(["nv-cli", "render", "frame.pnm", "--film-curve", "0.56,0.136,1.8"]).unwrap().command else { unreachable!() };
        assert_eq!(args.film_curve.as_deref(), Some("0.56,0.136,1.8"));
    }

    #[test]
    fn film_colour_takes_several_files() {
        let Cmd::FilmColour(args) = Cli::try_parse_from(["nv-cli", "film-colour", "a.pnm", "b.pnm", "c.pnm"]).unwrap().command else { unreachable!() };
        assert_eq!(args.files.len(), 3);
        assert!(Cli::try_parse_from(["nv-cli", "film-colour"]).is_err());
    }

    #[test]
    fn film_colour_takes_auto() {
        let Cmd::FilmColour(args) = Cli::try_parse_from(["nv-cli", "film-colour", "--auto", "a.pnm"]).unwrap().command else { unreachable!() };
        assert!(args.auto);
        let Cmd::FilmColour(args) = Cli::try_parse_from(["nv-cli", "film-colour", "a.pnm"]).unwrap().command else { unreachable!() };
        assert!(!args.auto);
    }
}
