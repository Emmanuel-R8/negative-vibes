use std::path::PathBuf;

use clap::Args;
use nv_process::film_colour::{self, SlideColour};
use nv_store::RawReader;

#[derive(Args)]
pub struct FilmColourArgs {
    /// Raw PNM scans of slides from one film (from `nv-cli scan`).
    #[arg(required = true)]
    pub files: Vec<PathBuf>,
}

/// Measure each slide's red and blue density, then the film's colour from the
/// group. Prints the `--film-density` value to render with.
pub fn run(args: FilmColourArgs) -> anyhow::Result<()> {
    let mut measured: Vec<(String, SlideColour)> = Vec::new();
    let mut blacks: Vec<[f32; 3]> = Vec::new();
    for path in &args.files {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string());
        let buf = match RawReader::read(path) {
            Ok(buf) => buf,
            Err(e) => {
                println!("{name}: could not be read: {e}");
                continue;
            }
        };
        // The film's black, off the whole scan as Fit Colour Curve… measures it.
        if let Some(k) = film_colour::measure_black(&nv_process::Proxy::from_raw(&buf, nv_process::DEFAULT_PROXY_PIXELS), None) {
            println!("{name}: black {:.2},{:.2},{:.2}", k[0], k[1], k[2]);
            blacks.push(k);
        }
        // As `render` does: the holder's mount is not part of the picture.
        let buf = match nv_process::aperture::picture_window(&buf) {
            Some([x0, y0, x1, y1]) if (x1 - x0 + 1, y1 - y0 + 1) != (buf.width, buf.effective_height()) => buf.crop(x0, y0, x1 - x0 + 1, y1 - y0 + 1),
            _ => buf,
        };
        let proxy = nv_process::Proxy::from_raw(&buf, nv_process::DEFAULT_PROXY_PIXELS);
        match film_colour::measure_slide(&proxy, None) {
            Some(s) => {
                println!("{name}: red {:.3} blue {:.3} mask {} pixels", s.red, s.blue, s.mask.len());
                measured.push((name, s));
            }
            None => println!("{name}: not measured (fewer than 4000 usable pixels in the picture)"),
        }
    }

    if let Some(k) = film_colour::combine_black(&blacks) {
        println!("film black: {:.2},{:.2},{:.2}", k[0], k[1], k[2]);
    }
    let slides: Vec<SlideColour> = measured.iter().map(|(_, s)| s.clone()).collect();
    match film_colour::combine(&slides) {
        None => println!("group: no result from {} measured slides (needs at least {}, and every share from 0.4 to 1.6)", slides.len(), film_colour::MIN_SLIDES),
        Some(g) => {
            println!("group: red {:.3} green 1.000 blue {:.3}", g.density[0], g.density[2]);
            println!("render with: --film-density {:.3},{:.3}", g.density[0], g.density[2]);
            if g.outliers.is_empty() {
                println!("outliers: none");
            } else {
                let names: Vec<&str> = g.outliers.iter().map(|&i| measured[i].0.as_str()).collect();
                println!("outliers: {}", names.join(", "));
            }
            if !g.sure {
                println!("uncertain: {} slides measured, {} needed for a sure result", slides.len(), film_colour::SURE_SLIDES);
            }
        }
    }
    Ok(())
}
