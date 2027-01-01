use std::path::PathBuf;

use clap::Args;
use nv_process::film_colour::{self, SlideColour};
use nv_process::film_fade;
use nv_process::film_modes::{self, SlideModes};
use nv_store::RawReader;

#[derive(Args)]
pub struct FilmColourArgs {
    /// Raw PNM scans of slides from one film (from `nv-cli scan`).
    #[arg(required = true)]
    pub files: Vec<PathBuf>,
    /// Also fit the commonest colour at each darkness (the "Automatic" fit).
    #[arg(long)]
    pub auto: bool,
}

/// Measure each slide's red and blue density, then the film's colour from the
/// group. Prints the `--film-density` value to render with.
pub fn run(args: FilmColourArgs) -> anyhow::Result<()> {
    let mut measured: Vec<(String, SlideColour)> = Vec::new();
    let mut blacks: Vec<[f32; 3]> = Vec::new();
    let mut modes: Vec<SlideModes> = Vec::new();
    let mut darkest: Vec<f32> = Vec::new();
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
        let whole = nv_process::Proxy::from_raw(&buf, nv_process::DEFAULT_PROXY_PIXELS);
        darkest.extend(film_fade::slide_black(&whole));
        if let Some(k) = film_colour::measure_black(&whole, Some(nv_process::aperture::picture_region(&whole))) {
            println!("{name}: black {:.2},{:.2},{:.2}", k[0], k[1], k[2]);
            blacks.push(k);
        }
        // As `render` does: the holder's mount is not part of the picture.
        let buf = match nv_process::aperture::picture_window(&buf) {
            Some([x0, y0, x1, y1]) if (x1 - x0 + 1, y1 - y0 + 1) != (buf.width, buf.effective_height()) => buf.crop(x0, y0, x1 - x0 + 1, y1 - y0 + 1),
            _ => buf,
        };
        let proxy = nv_process::Proxy::from_raw(&buf, nv_process::DEFAULT_PROXY_PIXELS);
        if args.auto {
            // The votes are small; the proxy is dropped at the end of this pass.
            match film_modes::slide_modes(&proxy, None) {
                Some(m) => modes.push(m),
                None => println!("{name}: no votes (too few usable pixels)"),
            }
        }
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
    let faded = film_fade::read(&darkest);
    println!("fading: {faded:?}, Restore Faded Colour {}", faded.setting());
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
    if args.auto {
        print_auto(&film_modes::fit_modes(&modes));
    }
    Ok(())
}

/// The mode fit, and the options that render with it.
fn print_auto(fit: &film_modes::ModeFit) {
    let s = fit.shares;
    println!("auto: blue share at 0.4 {:.3}, at 1.6 {:.3}; red share at 0.4 {:.3}, at 1.6 {:.3}", s[0], s[1], s[2], s[3]);
    if let Some(c) = &fit.curve {
        println!("auto curve: a {:.3}, b {:.3}, top {:.1}", c.blue[0], c.blue[1], c.top);
    }
    println!("auto whites: built-in {:.3}, curve {:.3} (lower is better)", fit.whites_built_in, fit.whites_curve);
    println!("auto halves: {:.3} (NaN under 6 slides)", fit.halves);
    println!("auto slides: {}", fit.slides);
    println!("auto verdict: {:?}", fit.verdict);
    match &fit.curve {
        Some(c) => {
            let black = c.black.map(|k| format!(",{:.2},{:.2},{:.2}", k[0], k[1], k[2])).unwrap_or_default();
            println!("render with: --film-density {:.3},{:.3} --film-curve {:.3},{:.3},{:.1}{black}", fit.density[0], fit.density[2], c.blue[0], c.blue[1], c.top);
        }
        None => println!("render with: --film-density {:.3},{:.3} (no curve)", fit.density[0], fit.density[2]),
    }
}
