//! Text typed into the properties panel's fields: kept with the object and
//! row it was typed for (a click elsewhere may change the selection first),
//! and put into the file when Enter is pressed or the focus leaves the field.

use super::Studio;

/// Text typed into a property field, with the object and row it was typed for.
#[derive(Clone, Debug)]
pub struct Typed {
    /// The field's value name (`v2_3`).
    pub name: String,
    pub text: String,
    pub object: String,
    pub row: super::rows::PropRow,
}

impl Studio {
    /// Sets the selected object's line `keyword` to `rest`; a refused edit goes to the output.
    pub(super) fn edit(&mut self, keyword: &str, rest: &str, merge: Option<&str>) {
        let [object] = &self.selected[..] else { return };
        let object = object.clone();
        self.edit_object(&object, keyword, rest, merge);
    }

    /// Sets `object`'s line `keyword` to `rest` (nothing while playing).
    pub(super) fn edit_object(&mut self, object: &str, keyword: &str, rest: &str, merge: Option<&str>) {
        if self.playing.is_some() {
            return;
        }
        let lines = self.finish_lines(object, keyword, rest);
        match self.doc.set_many(&lines, merge) {
            Ok(()) => self.rebuild(),
            Err(e) => self.say("error", format!("{object}: {e}")),
        }
    }

    /// The lines setting `object`'s `keyword` to `rest` writes. A roughness or reflectance edit
    /// on an object with the old `shiny`/`reflect` lines converts them in the same edit: the
    /// other number gets its own line at what they made it, and the old lines go, so the look
    /// changes only by the number edited.
    fn finish_lines<'a>(&self, object: &str, keyword: &'a str, rest: &str) -> Vec<(String, &'a str, String)> {
        let mut lines = vec![(object.to_string(), keyword, rest.to_string())];
        let o = self.doc.file.objects.iter().find(|o| o.name == object);
        let Some(o) = o.filter(|_| matches!(keyword, "roughness" | "reflectance")) else { return lines };
        let has = |k: &str| o.properties.iter().any(|p| p.value.keyword() == k);
        if !has("shiny") && !has("reflect") {
            return lines;
        }
        let (roughness, reflectance) = super::rows::legacy_finish(o);
        for (k, v) in [("roughness", roughness), ("reflectance", reflectance)] {
            if let Some(v) = v.filter(|_| k != keyword && !has(k)) {
                lines.push((object.to_string(), k, super::rows::short(v)));
            }
        }
        lines.push((object.to_string(), "shiny", String::new()));
        lines.push((object.to_string(), "reflect", String::new()));
        lines
    }

    /// Property row `row`'s line with field `i` set to `text`.
    pub(super) fn row_line(row: &super::rows::PropRow, i: usize, text: &str) -> Option<(String, String)> {
        let mut words: Vec<String> = row.fields.iter().map(|f| f.1.clone()).collect();
        *words.get_mut(i)? = text.trim().to_string();
        Some((row.keyword.clone(), words.join(" ")))
    }

    /// Keeps a field's text with the object and row on screen now (`vI_K`: field I of row K).
    pub(super) fn keep_typed(&mut self, name: &str, text: &str) {
        let k = name.split_once('_').and_then(|(_, k)| k.parse::<usize>().ok()).filter(|&k| k >= 1);
        let (Some(k), [object]) = (k, &self.selected[..]) else { return };
        let Some(row) = self.props.get(k - 1).cloned() else { return };
        let typed = Typed { name: name.to_string(), text: text.to_string(), object: object.clone(), row };
        self.typed.retain(|t| t.name != name);
        self.typed.push(typed);
    }

    /// A field's typed text goes into the file (`submit` or the focus leaving it),
    /// on the object it was typed for.
    pub(super) fn commit(&mut self, path: &str) {
        let Some(f) = self.ui.find(path) else { return };
        let Some(name) = self.ui.nodes[f].edit.clone() else { return };
        let Some(i) = self.typed.iter().position(|t| t.name == name) else { return };
        let typed = self.typed.remove(i);
        let field = name.strip_prefix('v').and_then(|r| r.split_once('_')).and_then(|(f, _)| f.parse::<usize>().ok());
        let Some(field) = field.filter(|&f| f >= 1) else { return };
        if let Some((keyword, rest)) = Self::row_line(&typed.row, field - 1, &typed.text) {
            self.edit_object(&typed.object, &keyword, &rest, None);
        }
    }
}
