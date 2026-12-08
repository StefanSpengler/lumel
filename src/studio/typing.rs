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
        match self.doc.set(object, keyword, rest, merge) {
            Ok(()) => self.rebuild(),
            Err(e) => self.say("error", format!("{object}: {e}")),
        }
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
