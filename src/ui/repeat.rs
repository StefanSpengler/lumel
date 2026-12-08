//! `repeat LIST [N]`: a panel whose children are a template, drawn once per
//! item of the script's list value LIST (`set_value("crates", tagged("crate"))`).
//!
//! The rows are made when the UI is built, N of them (a fixed pool, so
//! paths, focus, scrolling and replays work as for any element); row K is
//! shown while the list has K items or more (`layout.rs`). In row K's lines
//! `{index}` reads K and `{item}` reads `{LIST.K}`, the item's text, which
//! the game fills in each frame (`Game::value_texts`). Row K's paths end
//! their first part below the panel in `@K`: `list/row@2/name`.
//!
//! `window ROWS HEIGHT` on a scrolling repeat: a list too long to build
//! (thousands of objects) scrolls as if all ROWS rows of HEIGHT pixels were
//! there, while only the pool is built and laid out at the first row in
//! sight. Each step the UI sets the value `LIST_first` (rows scrolled past),
//! and the game sets LIST to the items from there: row K shows item
//! `LIST_first + K`. Rows must be HEIGHT tall with no gap. `LIST_below` is
//! the rows not yet in sight under it, so the UI can say there are more.

use super::{Element, Placed, Prop, UiFile};
use std::borrow::Cow;

/// The most rows a repeat makes, and how many when it doesn't say.
pub const MOST: u16 = 500;
pub const DEFAULT: u16 = 50;

/// `file` with every repeat panel's children made into its rows (the
/// file itself when it has none). A repeat inside a row repeats nothing
/// more (`check` says so).
pub(super) fn expand(file: &UiFile) -> Cow<'_, UiFile> {
    let repeats = |e: &Element| e.get(|p| if let Prop::Repeat(name, n) = p { Some((name.clone(), *n)) } else { None });
    if !file.elements.iter().any(|e| repeats(e).is_some()) {
        return Cow::Borrowed(file);
    }
    let mut out = Vec::with_capacity(file.elements.len());
    let mut taken = vec![false; file.elements.len()];
    for (i, e) in file.elements.iter().enumerate() {
        if taken[i] {
            continue;
        }
        out.push(e.clone());
        let Some((name, n)) = repeats(e) else { continue };
        let prefix = format!("{}/", e.path);
        let template: Vec<usize> =
            (i + 1..file.elements.len()).filter(|&j| file.elements[j].path.starts_with(&prefix)).collect();
        for k in 1..=n as usize {
            for &j in &template {
                out.push(row(&file.elements[j], &prefix, &name, k));
            }
        }
        for j in template {
            taken[j] = true;
        }
    }
    Cow::Owned(UiFile { elements: out, ..file.clone() })
}

/// Template element `e` as it is in row `k`.
fn row(e: &Element, prefix: &str, name: &str, k: usize) -> Element {
    let rest = &e.path[prefix.len()..];
    let path = match rest.split_once('/') {
        Some((first, tail)) => format!("{prefix}{first}@{k}/{tail}"),
        None => format!("{prefix}{rest}@{k}"),
    };
    let props = e.props.iter().map(|p| Placed { value: fill(&p.value, name, k), ..p.clone() }).collect();
    Element { path, props, ..e.clone() }
}

/// The line with `{index}` and `{item}` filled in for row `k` (as it was if it has neither).
fn fill(p: &Prop, name: &str, k: usize) -> Prop {
    let text = super::write::prop_text(p);
    if !text.contains("{index}") && !text.contains("{item}") {
        return p.clone();
    }
    let text = text.replace("{index}", &k.to_string()).replace("{item}", &format!("{{{name}.{k}}}"));
    let read = || {
        let (code, _, quoted) = super::parse::split(&text).ok()?;
        let words: Vec<&str> = code.split_whitespace().collect();
        let (keyword, args) = words.split_first()?;
        super::props::property(&keyword.to_ascii_lowercase(), args, quoted.as_deref()).ok()
    };
    read().unwrap_or_else(|| p.clone())
}

/// Row `k` of the repeat whose list is `name`, if node path `path` (with
/// parent `parent`'s repeat) starts one: its last part ends in `@K`.
pub(super) fn row_of(parent_repeat: Option<&(String, u16)>, path: &str) -> Option<(String, usize)> {
    let (name, _) = parent_repeat?;
    let last = path.rsplit('/').next()?;
    let k = last.rsplit_once('@')?.1.parse().ok()?;
    Some((name.clone(), k))
}

/// Each window's rows scrolled past and rows still below the last one in
/// sight, as `LIST_first` and `LIST_below` values, from a layout `laid`.
pub fn window_firsts(ui: &super::Ui, laid: &[super::Laid]) -> Vec<(String, usize)> {
    let windows = ui.nodes.iter().enumerate().filter_map(|(i, n)| Some((i, n.window?, n.repeat.as_ref()?)));
    windows
        .flat_map(|(i, [_, row], (list, _))| {
            let first = super::first_row(laid[i].scrolled, row);
            // A row cut by the bottom edge counts as below: it is not all in sight.
            let below = ((laid[i].scroll_max - laid[i].scrolled) / row.max(1.0)).ceil().max(0.0) as usize;
            [(format!("{list}_first"), first), (format!("{list}_below"), below)]
        })
        .collect()
}

/// How many items the list value `name` has now (0 until a script sets it).
pub(super) fn count(values: &super::Values, name: &str) -> usize {
    values.named.iter().find(|(n, _)| n == name).and_then(|(_, t)| t.parse().ok()).unwrap_or(0)
}
