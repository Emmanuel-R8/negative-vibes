# What is in this folder

This folder is one **roll** of film, scanned with Negative Vibes. It holds the untouched scans, the
settings that turn them into pictures, and usually the finished pictures. This file explains all of
it to a person or an AI agent who has only the folder. It was written when the roll was made and the
app never changes it, so a later version of the app may have added things.

The idea: **a scan is never edited.** Every correction is a number in `roll.json`, and the picture is
made again from the scan and those numbers each time it is shown or exported.

## Rules for working here

- Never change or delete anything in `raw/`. Those are the only originals, and replacing one means
  scanning the film again.
- Close the roll in the app before changing a JSON file. The app keeps the roll in memory and writes
  the whole file again a few seconds after an edit, so a change made meanwhile is lost.
- Make a copy of `roll.json` before changing it, and keep it valid JSON. A roll whose `roll.json`
  does not parse will not open.
- Do not rename files in `raw/`: `roll.json` names them. This folder itself may be renamed or moved.
  The name shown in the app is `name` in `roll.json`, not the folder's name.
- To get finished pictures, export from the app. Do not treat a scan as a finished picture: it is
  dark, linear and, for negatives, inverted and orange.

## Files

| File | What it is | If it is lost |
|---|---|---|
| `roll.json` | The roll, its frames and every setting | The edits are gone |
| `raw/frame-NN.tif` | The full scan of frame NN | Scan the film again |
| `raw/frame-NN.prev.tif` | The low-resolution preview used to find and crop the frame | Preview again |
| `exported/` | Finished pictures, unless another folder was chosen | Export again |
| `exports.json` | What was exported, when, with which settings | Only the history |
| `history.json` | Undo steps of each frame, up to 30 | Only undo |
| `session.json` | Selection, zoom, closed suggestions, points clicked for Fit Colour Curve | Only the view |
| `google-photos.json` | The Google Photos album of the roll, if one was used | A new album is made |
| `thumbs/` | Reserved for small pictures, often empty | Nothing |

Some appear only when first needed. A scan's name can carry extra characters in front of
`frame-NN`, so always take the name from `roll.json`. Names that begin with a dot and end in `.part`
or `.tmp` are unfinished writes.

**The scans** are TIFF, normally 16 bits per sample, straight from the scanner: linear light (no
gamma), the scanner's own red, green and blue, and no colour profile. A fourth sample, when present,
is **infrared**, in which dust shows up and most film dyes do not. It is not transparency. Ordinary
viewers show these files too dark.

## How to read `roll.json`

- `schema`: version of the file's layout. `id`: identifies the roll whatever its folder is called.
- `name`, `notes`, `film_stock`, `device_id` (the scanner). `created`: seconds since 1970, in UTC.
- `settings`: what applies to the whole roll (below).
- `frames`: the pictures, in the order shown.

Each frame has:

- `id`: never reused. `index`: the frame's number, as in `frame-07.tif`. A number can be given to
  another picture after a deletion, so use `id` to be sure.
- `label`: the person's own name for it. `rating`: -1 is rejected, 0 or null is unrated.
- `state`: `empty`, `previewed`, `scanned`, `needs-rescan` or `exported`.
- `preview`, `preview_size` (width and height in pixels), `preview_dpi`: the preview in `raw/`.
  Several frames can share one preview.
- `raw`: the scan, or null. `filename` is in `raw/`; `width_px` and `height_px`; `has_ir` says
  whether infrared was recorded; `black` is the green density of the darkest part (0: none found);
  `scan` holds `scanner`, `resolution_dpi` (0 when unknown), `depth`
  (bits), `channels` and `scanned_at`.
- `geometry`: `crop` is `[x, y, width, height]` in pixels **of the preview**, not of the scan;
  `rotation` counts quarter turns clockwise; `flip_h` and `flip_v` mirror it; `angle` straightens it,
  in degrees clockwise.
- `overrides`: the frame's own corrections (next section).
- `metadata`: the frame's own caption, place and so on, where they differ from the roll's.

`settings` has the scanning choices `resolution_dpi`, `with_ir` (infrared), `samples` (passes
averaged) and `long_exposure` (a second, longer pass), then `process` (the corrections) and `export`.
With `restore_auto` true, and no `acr` on the roll or the frame, the amount of faded colour restored is
automatic: 40 for colour negatives, 0 for other slides and black and white, and for Kodachrome twice
the percentage of colour lost. The loss is how far the scans' common `black` falls short of 3.12, from
five slides on, scanned with an OpticFilm 8200i; below 6 % it counts as none. Without `restore_auto`
(older rolls) the amount is 40 for every film, slides included, until Automatic is pressed in the app.

The `image_type` directly under `settings` is an old field and is not used; read the one in `process`.

### Which correction applies to a frame

Three layers, each on top of the one before:

1. the app's defaults;
2. `settings.process`, for the whole roll;
3. the frame's `overrides`.

`null` or a missing field means "not set here, use the layer below". It does not mean zero.

```python
import json
roll = json.load(open("roll.json"))
for f in roll["frames"]:
    eff = {k: v for k, v in roll["settings"]["process"].items() if v is not None}
    eff |= {k: v for k, v in f["overrides"].items() if v is not None}
    print(f["index"], f["label"], f["raw"] and f["raw"]["filename"], eff.get("image_type"), eff.get("balance"))
```

### The corrections (`process` and `overrides`)

| Field | Meaning | Default |
|---|---|---|
| `look` | Version of the rendering. An old roll keeps its look in a newer app | 1 when missing |
| `image_type` | `colour-negative`, `bw-negative`, `positive` (ordinary slide) or `kodachrome` | |
| `profile`, `film` | Id of the film profile, and a full copy of it. The copy is what is used | |
| `film_base` | Red, green, blue of the bare film, 0 to 1. Negatives only | measured |
| `d_max` | Density that becomes white, per channel. Negatives only | measured |
| `cast_fit` | `[offset, slope]` per channel for cast removal. Negatives only | measured |
| `cast_removal` | Strength of the automatic colour correction, 0 to 1 | 1 |
| `film_density` | Kodachrome: red, green and blue density of a grey, as shares of green | `[0.888, 1, 0.687]` |
| `film_curve` | Kodachrome: blue as a curve instead of one share (below) | none |
| `input` | The scanner's IT8 profile, with `name`, `matrix` and `trc`. Slides only. **An empty `name` means no profile**, chosen on purpose | none |
| `exposure` | In stops. Negatives, and slides with a scanner profile | 0 |
| `balance` | Multiplies red, green and blue: the white balance | `[1, 1, 1]` |
| `black_point`, `white_point` | Brightness that becomes black, and white, 0 to 1 | 0, 1 |
| `midtone` | Above 1 is brighter | 1 |
| `contrast` | -1 to 1 | 0 |
| `curves` | `master`, `r`, `g`, `b`: points `[in, out]` from 0 to 1 | straight |
| `saturation` | -1 is grey, 1 is twice as colourful | 0 |
| `acr` | Brings back dull, faded colour, 0 to 100 | 40, or see `restore_auto` |
| `wheel` | Tint of shadows, midtones, highlights as `[x, y]`: the direction is the hue (0° red, 120° green, 240° blue), the length the amount | none |
| `selective` | For red, yellow, green, cyan, blue, magenta: `[hue, saturation, lightness]`, -1 to 1 | 0 |
| `grey_enabled`, `grey_weights` | Turn into grey, with these channel weights | off |
| `dust_mode` | `off`, `correct`, or `mark` (show what was found) | `correct` |
| `dust_method` | `infrared`, or `software` (looks in the picture itself). Infrared is not used on black and white film or Kodachrome | `infrared` |
| `dust_detection` | Sensitivity, 1 to 20 | 12 |
| `dust_defect` | `dark`, `bright` or `both` | `dark` |
| `dust_exclude`, `dust_include` | Brush strokes: never repair here, always repair here. Points are fractions of the whole scan | none |
| `deconv_strength` | Undo the scanner's own blur, in percent | 100 |
| `usm_enabled`, `usm_amount`, `usm_radius`, `usm_threshold` | Sharpening: percent, pixels, 8-bit levels | off |
| `noise` | `off`, `light`, `medium` or `strong` | `off` |
| `local_contrast` | In percent | 0 |
| `light_balance` | Evens out a slide that has both deep shade and bright sun, and leaves others alone. New rolls start with `true` | false |

`film` is a film profile: `schema`, `id`, `vendor`, `name`, `iso`, `kind`, `base_rgb` (bare film),
`gamma` and `crosstalk` (how the dyes respond and overlap), `density_max`, `curve_toe` and
`curve_shoulder` (the print curve), `source` and `measured_on`. Slides carry one but do not use it.

### Export settings (`settings.export`)

- `format` (`tiff`, `jpeg`, `png` or `dng`), `bit_depth`, `compression` (TIFF only), `jpeg_quality`
  (JPEG only: a PNG or TIFF is lossless whatever this says), `colour_space`, `embed_profile`, `grey`.
- `size`: its `kind`, with a value for some kinds. `original` is the full size.
- `folder`: null is `exported` in this folder. A relative path starts at this folder.
- `template`: how files are named. `{roll}`, `{frame}`, `{label}`, `{film}` and `{date}` (the day of
  the export) are filled in.
- `after_scan`: export by itself after each scan. `replace_previous`: write over the earlier export
  of the same frame instead of adding "(2)".
- `metadata`: written into the files when `embed_metadata` is true. `creator`, `title`, `headline`,
  `caption`, `keywords`, `copyright`, `credit`, `source`, `instructions`, `place`, `city`,
  `province`, `country`, `gps`, `private_location` (when true, the place is left out of the files),
  `date_taken`, `camera`, `lens`, `film_stock` and `scanner`. **Respect `private_location`: do not
  repeat the place or `gps` of such a roll anywhere.**
- `google_photos`, `google_album`, `google_album_name`: sending to Google Photos.

`exports.json` is a list, oldest first: `frame` and `frame_id`, `file` (relative to this folder when it
is inside; older entries may hold a full path), `width`, `height`, `bytes`, `at` (UTC) and the
`settings` used.

## How the colour is corrected

The order is always the same: dust repair, undoing the scanner's blur, **conversion**, tone, colour,
sharpening and noise, output. Cropping and turning do not change colour. Values below run from 0 to 1
in linear light, and *density* is `-log10(light)`: the darker the film, the higher the density.

### Colour negatives

1. Density above the bare film, per channel: `D = log10(film_base / scan)`, never below 0. This
   removes the orange mask. `film_base` is measured at the edge of the scan unless it is set.
2. The film profile's `gamma` and `crosstalk` correct for the film's dyes.
3. Cast removal: red and blue density are lined up with green by a straight line,
   `(D - offset) / slope`, so that greys come out grey. The line is fitted to the picture unless
   `cast_fit` is set. `cast_removal` blends it in.
4. Divided by `d_max`, multiplied by `2^exposure`, cut to 0 to 1, and passed through the profile's
   S-shaped print curve. Dense film becomes bright, which is the inversion.

**Analyse Roll** in the app stores the median `film_base`, `d_max` and `cast_fit` of the frames on
the roll, so that every frame is converted alike. Black and white negatives go the same way and then
become one grey channel.

### Slides (`positive`)

Each channel is stretched so that its darkest value becomes 0 and its brightest 1, leaving out the
outermost 0.01 %. That also acts as a simple white balance. With a scanner profile in `input` there is
no stretch: the profile gives the colour and only `exposure` applies.

### Kodachrome

On a scan of Kodachrome a grey object is not grey: its red and blue density are smaller than its
green, and by a *proportion*, so a white balance cannot remove it. The correction uses that
proportion. With `u` the green density of a grey object:

- red density is `film_density[0] * u`;
- blue density is `film_density[2] * u`, or with a `film_curve`, `a*u + b*u²`.

Each channel is taken back to `u`, all three are given one common white, and `cast_removal` blends
the result with the plain slide. In `film_curve`, `blue` is `[a, b]`; `top` is the densest grey that
was measured; `black` is the film's own black as red, green and blue density, and above `top` red and
blue run straight to it. A curve of all zeros means "no curve, on purpose".

Where the numbers come from:

- Nothing set: the built-in shares, measured on white objects in eight slides of 1969.
- **Measure Film Colour** sets `film_density` from the brightest, mostly white, parts of this roll.
- **Fit Colour Curve** sets `film_curve`, from greys a person clicked or, with **Automatic**, from the
  commonest colour at each darkness over all the slides. Automatic refuses a curve that the whites of
  the roll do not confirm.

The curve is measured on full scans and is not used on previews, so a preview and its scan can differ
a little. A scanner profile in `input` replaces this whole correction.

### Tone and colour, for every film

1. `balance` multiplies the channels.
2. `black_point`, `white_point`, `midtone` and `contrast` change the brightness and carry the three
   channels along, so they do not shift the colour.
3. `curves`, on values encoded with gamma 2.2.
4. `wheel`, `selective`, `saturation` and `acr`, on sRGB-encoded values. Then grey, if chosen.

### When a picture has a colour cast

- **Every frame has it:** the film correction is at fault. Look at `image_type` first, then
  `film_density` and `film_curve` for Kodachrome, or `film_base` and `cast_fit` for negatives, in
  `settings.process`. Do not repair it frame by frame.
- **One frame has it:** look in that frame's `overrides` for a `balance`, `film_density` or
  `film_curve` of its own. An old manual `balance` still applies after the roll's correction was
  changed, and then corrects twice.
- **Light of the scene**, such as shade or lamps: that is a `balance` on the frame.
