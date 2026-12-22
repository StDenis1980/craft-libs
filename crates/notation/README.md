# craft-notation

A score model for music notation, and a MusicXML importer. Bytes in, a model out. No file access,
so the crate builds for wasm32.

This is a first, exploratory version: the model may still change.

| Format | Read | Write |
|---|---|---|
| MusicXML, `score-partwise`, uncompressed (`.musicxml`, `.xml`) | partly | no |
| Compressed MusicXML (`.mxl`) | as plain MusicXML | no |
| `score-timewise` | refused | no |

## Editing

`Editor` changes a score by patching its own file, so what the model does not hold is not lost,
and a file saved without edits is the file that was opened. It changes written pitch (by letter,
semitone or octave), moves tied notes together, keeps the accidentals around a change right,
writes and deletes notes, changes their length keeping the measure full, and can undo and redo.

`new_score` writes the file of an empty score (instruments from `INSTRUMENTS`, key, meter, number
of measures), and `Editor::append_measure` / `remove_last_measure` change its length at the end.
Only a last measure with no notes can be removed.

## What is kept

Title, composer, parts and their staff count; keys, meters and clefs; notes, chords, rests, voices,
staves, dots, tuplets, ties, slurs, beams, grace and cue notes; articulations, fermatas and lyrics;
dynamics, text, tempo marks, hairpins and pedal marks; chord symbols; transposing instruments; repeat barlines and endings. Times are exact fractions of
a whole note.

Page layout and playback data are dropped silently. Everything else the importer does not keep
(for example ornaments, figured bass, timewise scores) is either refused
or listed in `Import::skipped`; show that list to the user.

```no_run
# fn main() -> Result<(), Box<dyn std::error::Error>> {
let bytes = std::fs::read("song.musicxml")?;
let import = craft_notation::import_musicxml(&bytes)?;
for skipped in &import.skipped {
    eprintln!("not imported: {} ({})", skipped.element, skipped.count);
}
# Ok(())
# }
```
