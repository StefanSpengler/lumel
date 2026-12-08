//! Reading typed fields out of the glTF JSON, each error naming its JSON
//! path (`accessors[3].count: ...`). A missing optional field is `None`; a
//! field of the wrong type or out of range is an error, never a guess.

use super::json::Json;

/// The JSON path of `key` in the object at `path`.
pub fn at(path: &str, key: &str) -> String {
    match path.is_empty() {
        true => key.to_string(),
        false => format!("{path}.{key}"),
    }
}

/// The objects of the top-level array `key` (none when it is missing).
pub fn list<'a>(root: &'a Json, key: &str) -> Result<&'a [Json], String> {
    match root.get(key) {
        None => Ok(&[]),
        Some(Json::Arr(items)) => {
            if let Some(i) = items.iter().position(|v| !matches!(v, Json::Obj(_))) {
                return Err(format!("{key}[{i}]: must be an object"));
            }
            Ok(items)
        }
        Some(_) => Err(format!("{key}: must be an array")),
    }
}

/// A whole number from 0 to 2^53 (JSON can't say more exactly).
pub fn uint(v: &Json, key: &str, path: &str) -> Result<Option<u64>, String> {
    match v.get(key) {
        None => Ok(None),
        Some(Json::Num(n)) if *n >= 0.0 && n.fract() == 0.0 && *n <= 9_007_199_254_740_992.0 => Ok(Some(*n as u64)),
        Some(_) => Err(format!("{}: must be a whole number of 0 or more", at(path, key))),
    }
}

/// [`uint`] that must be there.
pub fn needed_uint(v: &Json, key: &str, path: &str) -> Result<u64, String> {
    uint(v, key, path)?.ok_or_else(|| format!("{}: is missing", at(path, key)))
}

/// An index into a list of `len` things called `what` (glTF indices start at 0).
pub fn index(v: &Json, key: &str, path: &str, len: usize, what: &str) -> Result<Option<usize>, String> {
    match uint(v, key, path)? {
        None => Ok(None),
        Some(i) if (i as usize) < len && i < u32::MAX as u64 => Ok(Some(i as usize)),
        Some(i) => Err(format!("{}: {what} {i} is not there (the file has {len})", at(path, key))),
    }
}

/// [`index`] that must be there.
pub fn needed_index(v: &Json, key: &str, path: &str, len: usize, what: &str) -> Result<usize, String> {
    index(v, key, path, len, what)?.ok_or_else(|| format!("{}: is missing", at(path, key)))
}

/// A finite number.
pub fn number(v: &Json, key: &str, path: &str) -> Result<Option<f64>, String> {
    match v.get(key) {
        None => Ok(None),
        Some(Json::Num(n)) => Ok(Some(*n)),
        Some(_) => Err(format!("{}: must be a number", at(path, key))),
    }
}

/// An array of exactly `N` numbers.
pub fn numbers<const N: usize>(v: &Json, key: &str, path: &str) -> Result<Option<[f64; N]>, String> {
    let Some(value) = v.get(key) else { return Ok(None) };
    let bad = || format!("{}: must be an array of {N} numbers", at(path, key));
    let items = value.items().filter(|items| items.len() == N).ok_or_else(bad)?;
    let mut out = [0.0; N];
    for (o, item) in out.iter_mut().zip(items) {
        let Json::Num(n) = item else { return Err(bad()) };
        *o = *n;
    }
    Ok(Some(out))
}

/// A string.
pub fn string<'a>(v: &'a Json, key: &str, path: &str) -> Result<Option<&'a str>, String> {
    match v.get(key) {
        None => Ok(None),
        Some(Json::Str(s)) => Ok(Some(s)),
        Some(_) => Err(format!("{}: must be a string", at(path, key))),
    }
}

/// `true` or `false`.
pub fn boolean(v: &Json, key: &str, path: &str) -> Result<Option<bool>, String> {
    match v.get(key) {
        None => Ok(None),
        Some(Json::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(format!("{}: must be true or false", at(path, key))),
    }
}

/// An object (or `None`).
pub fn object<'a>(v: &'a Json, key: &str, path: &str) -> Result<Option<&'a Json>, String> {
    match v.get(key) {
        None => Ok(None),
        Some(o @ Json::Obj(_)) => Ok(Some(o)),
        Some(_) => Err(format!("{}: must be an object", at(path, key))),
    }
}

/// Things the loader read past without using, each said once (what `check` lists).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Notes(pub Vec<String>);

impl Notes {
    pub fn add(&mut self, note: String) {
        if !self.0.contains(&note) {
            self.0.push(note);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::json::parse;
    use super::*;

    #[test]
    fn errors_name_the_json_path() {
        let v = parse(br#"{"a": -1, "b": 2.5, "c": 7, "d": [1, 2], "e": "x", "f": 1}"#).unwrap();
        assert_eq!(uint(&v, "a", "meshes[0]").unwrap_err(), "meshes[0].a: must be a whole number of 0 or more");
        assert!(uint(&v, "b", "").unwrap_err().starts_with("b: must be a whole number"));
        assert_eq!(
            index(&v, "c", "nodes[2]", 7, "mesh").unwrap_err(),
            "nodes[2].c: mesh 7 is not there (the file has 7)"
        );
        assert_eq!(index(&v, "c", "", 8, "mesh"), Ok(Some(7)));
        assert_eq!(numbers::<2>(&v, "d", ""), Ok(Some([1.0, 2.0])));
        assert!(numbers::<3>(&v, "d", "x").unwrap_err().contains("x.d: must be an array of 3 numbers"));
        assert_eq!(string(&v, "e", ""), Ok(Some("x")));
        assert!(boolean(&v, "f", "").is_err() && object(&v, "f", "").is_err() && string(&v, "f", "").is_err());
        assert_eq!(needed_uint(&v, "zz", "p").unwrap_err(), "p.zz: is missing");
        let root = parse(br#"{"meshes": [{}, 3]}"#).unwrap();
        assert_eq!(list(&root, "meshes").unwrap_err(), "meshes[1]: must be an object");
        assert_eq!(list(&root, "nodes").map(|l| l.len()), Ok(0));
    }
}
