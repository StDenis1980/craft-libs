# craft-engrave

Lays a [`craft-notation`](../notation) score out into pages, and writes them as SVG. No file access,
so the crate builds for wasm32. This is a first version: it is meant to make scores readable, not
yet publication quality.

Music symbols are [SMuFL](https://w3c.github.io/smufl/latest/) code points. Give `to_svg` a SMuFL
font (for example [Bravura](https://github.com/steinbergmedia/bravura), OFL-1.1) to embed.

```no_run
# fn main() -> Result<(), Box<dyn std::error::Error>> {
let score = craft_notation::import_musicxml(&std::fs::read("song.musicxml")?)?.score;
let font = std::fs::read("Bravura.otf")?;
let options = craft_engrave::Options::for_score(&score);
for (number, page) in craft_engrave::engrave(&score, &options)?.iter().enumerate() {
    let svg = craft_engrave::to_svg(page, &options, &craft_engrave::SvgOptions { font: Some(&font), font_family: "" });
    std::fs::write(format!("page{}.svg", number + 1), svg)?;
}
# Ok(())
# }
```

## What it takes from the file

The page size, system distance, system breaks, page breaks (unless the page would be left half
empty), centred credits and the copyright notice. Full pages spread their systems to the foot.

## Not yet

Collision avoidance (close marks can overlap), the file's chord symbol style, cross-staff beams,
octave lines, segno and coda signs, courtesy key signatures, PDF output.
