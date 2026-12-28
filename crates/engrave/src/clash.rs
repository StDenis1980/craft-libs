//! Lettering that lies on other lettering or on a note.

use craft_notation::NoteRef;

use crate::{Anchor, Item, Page};

#[derive(Clone, Copy)]
struct Box {
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
}

impl Box {
    fn area(self) -> f32 {
        (self.right - self.left).max(0.0) * (self.bottom - self.top).max(0.0)
    }

    /// Whether more than a quarter of the smaller one is covered.
    fn covers(self, other: Box) -> bool {
        let shared = Box {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        };
        shared.area() > 0.25 * self.area().min(other.area())
    }
}

/// The room a text takes, from an average letter width: the fonts are not measured here.
fn lettering(item: &Item) -> Option<(Box, f32, f32)> {
    let Item::Text { x, y, size, anchor, bold, text, .. } = item else { return None };
    let width = text.chars().count() as f32 * size * if *bold { 0.52 } else { 0.46 };
    let left = match anchor {
        Anchor::Start => *x,
        Anchor::Middle => x - width / 2.0,
        Anchor::End => x - width,
    };
    Some((Box { left, top: y - size * 0.7, right: left + width, bottom: y + size * 0.15 }, *x, *y))
}

/// The places where a text covers another or a note, each named by the note nearest to it,
/// with the page it is on. A guess from the size of the lettering: something to look at.
pub fn crowded(pages: &[Page]) -> Vec<(usize, NoteRef)> {
    let mut found = Vec::new();
    for (number, page) in pages.iter().enumerate() {
        let texts: Vec<(Box, f32, f32)> = page.items.iter().filter_map(lettering).collect();
        let heads: Vec<Box> = page.heads.iter().map(|h| Box { left: h.x - 0.55, top: h.y - 0.45, right: h.x + 0.55, bottom: h.y + 0.45 }).collect();
        for (i, &(place, x, y)) in texts.iter().enumerate() {
            let on_text = texts.iter().skip(i + 1).any(|other| place.covers(other.0));
            if !on_text && !heads.iter().any(|head| head.covers(place)) {
                continue;
            }
            let far = |hx: f32, hy: f32| (hx - x).powi(2) + (hy - y).powi(2);
            let near = page.heads.iter().min_by(|a, b| far(a.x, a.y).total_cmp(&far(b.x, b.y)));
            if let Some(head) = near
                && !found.iter().any(|f: &(usize, NoteRef)| f.1.part == head.note.part && f.1.measure == head.note.measure)
            {
                found.push((number, head.note));
            }
        }
    }
    found
}
