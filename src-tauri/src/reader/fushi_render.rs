//! Fushi's answers in the shapes Kimochi's own pop-up reads (the Yomitan API's `/tokenize` and
//! `/ankiFields`; see `yomitan.rs`), so the pop-up, the scanner, the word cursor and the card
//! builder need to know nothing about Fushi. Pure: the requests are `fushi.rs`'s.
//!
//! Fushi reads Yomitan dictionaries and hands their definitions over as they are in the
//! dictionary (structured content), where Yomitan's API hands over finished HTML, so the HTML is
//! made here, with the class and `data-sc-*` names Yomitan's has: dictionaries' own styles and
//! note types' CSS are written against those.
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fmt::Write;

use super::yomitan::DictionaryMediaTarget;

/// Text made safe for HTML content and double-quoted attributes.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}

fn string<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

fn list<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value.get(key).and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default()
}

/// `fontWeight` → `font-weight`.
fn kebab(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_uppercase() {
            out.push('-');
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

// ---------------------------------------------------------------- /tokenize

/// `/api/lookup/lemmas`' words for one text, as a `/tokenize` answer: a token per word, with a
/// headword whose source is the whole matched text, and the text between words as tokens without
/// headwords. Fushi counts in UTF-16 units. None when it gave no words (`tokens: null`).
pub fn tokenize(text: &str, answer: &Value) -> Option<Value> {
    let words = answer.get("tokens")?.get(0)?.as_array()?;
    let units: Vec<u16> = text.encode_utf16().collect();
    let slice = |from: usize, to: usize| String::from_utf16_lossy(&units[from..to]);
    let mut content = Vec::new();
    let mut at = 0;
    for word in words {
        let (Some(start), Some(length)) = (word.get(0).and_then(Value::as_u64), word.get(1).and_then(Value::as_u64))
        else {
            continue;
        };
        let (start, length) = (start as usize, length as usize);
        let Some(end) = start.checked_add(length).filter(|end| *end <= units.len()) else { continue };
        if start < at || length == 0 {
            continue;
        }
        if start > at {
            content.push(json!([{ "text": slice(at, start), "reading": "" }]));
        }
        let matched = slice(start, end);
        let headwords: Vec<Value> = match word.get(2) {
            Some(Value::Array(lemmas)) => lemmas.iter().filter_map(Value::as_str).collect(),
            // Before Fushi listed every candidate it answered with one.
            Some(Value::String(lemma)) => vec![lemma.as_str()],
            _ => Vec::new(),
        }
        .into_iter()
        .map(|lemma| json!([{ "term": lemma, "reading": "", "sources": [{ "originalText": matched }] }]))
        .collect();
        content.push(json!([{ "text": matched, "reading": "", "headwords": headwords }]));
        at = end;
    }
    if at < units.len() {
        content.push(json!([{ "text": slice(at, units.len()), "reading": "" }]));
    }
    Some(json!([{ "id": "scan", "source": "scanning-parser", "dictionary": null, "index": 0, "content": content }]))
}

// ---------------------------------------------------------------- definitions

/// The elements structured content may use (Yomitan's `structured-content` schema).
const TAGS: &[&str] = &[
    "br", "ruby", "rt", "rp", "table", "thead", "tbody", "tfoot", "tr", "td", "th", "span", "div", "ol", "ul", "li",
    "details", "summary", "a", "img",
];

/// The styles it may set, likewise.
const STYLES: &[&str] = &[
    "fontStyle",
    "fontWeight",
    "fontSize",
    "color",
    "background",
    "backgroundColor",
    "textDecorationLine",
    "textDecorationStyle",
    "textDecorationColor",
    "borderColor",
    "borderStyle",
    "borderRadius",
    "borderWidth",
    "clipPath",
    "verticalAlign",
    "textAlign",
    "textEmphasis",
    "textShadow",
    "margin",
    "marginTop",
    "marginLeft",
    "marginRight",
    "marginBottom",
    "padding",
    "paddingTop",
    "paddingLeft",
    "paddingRight",
    "paddingBottom",
    "wordBreak",
    "whiteSpace",
    "cursor",
    "listStyleType",
];

fn style_attribute(style: &Map<String, Value>) -> String {
    let mut out = String::new();
    for (name, value) in style {
        if !STYLES.contains(&name.as_str()) {
            continue;
        }
        let value = match value {
            // Yomitan's schema gives bare numbers for margins, in em.
            Value::Number(n) if name.starts_with("margin") || name.starts_with("padding") => format!("{n}em"),
            Value::Number(n) => n.to_string(),
            Value::String(s) => s.clone(),
            Value::Array(items) => items.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" "),
            _ => continue,
        };
        let lower = value.to_ascii_lowercase();
        // One value for one property, and nothing that could load a file.
        if value.contains([';', '{', '}', '\\']) || lower.contains("url(") || lower.contains("image-set(") {
            continue;
        }
        let _ = write!(out, "{}:{value};", kebab(name));
    }
    out
}

/// The filename an image has on an Anki card and in the pop-up's media.
pub fn media_filename(target: &DictionaryMediaTarget) -> String {
    let digest = Sha256::digest(format!("{}\0{}", target.dictionary, target.path));
    let id: String = digest.iter().take(10).map(|b| format!("{b:02x}")).collect();
    let extension: String = target
        .path
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .filter(|e| (1..=5).contains(&e.len()) && e.chars().all(|c| c.is_ascii_alphanumeric()))
        .unwrap_or_else(|| "png".into());
    format!("kimochi_fushi_{id}.{extension}")
}

/// Definitions as HTML, collecting the images they show in document order.
struct Definitions<'a> {
    dictionary: &'a str,
    /// The language being read: a cross-reference without a language of its own is in it.
    language: &'a str,
    /// Whether images name their file (`media_filename`), for an answer that carries the files.
    media: bool,
    images: &'a mut Vec<DictionaryMediaTarget>,
    out: String,
}

impl Definitions<'_> {
    fn text(&mut self, text: &str) {
        self.out.push_str(&escape(text).replace('\n', "<br>"));
    }

    fn image(&mut self, node: &Value) {
        let path = string(node, "path");
        if path.is_empty() {
            return;
        }
        let target = DictionaryMediaTarget { dictionary: self.dictionary.to_string(), path: path.to_string() };
        self.out.push_str("<img");
        if self.media {
            let _ = write!(self.out, " src=\"{}\"", media_filename(&target));
        }
        let alt = [string(node, "alt"), string(node, "description")].into_iter().find(|s| !s.is_empty()).unwrap_or("");
        let _ = write!(self.out, " alt=\"{}\"", escape(alt));
        if let Some(title) = node.get("title").and_then(Value::as_str) {
            let _ = write!(self.out, " title=\"{}\"", escape(title));
        }
        let unit = if string(node, "sizeUnits") == "em" { "em" } else { "px" };
        let mut style = String::from("max-width:100%;");
        for side in ["width", "height"] {
            if let Some(size) = node.get(side).and_then(Value::as_f64).filter(|s| *s > 0.0) {
                let _ = write!(style, "{side}:{size}{unit};");
            }
        }
        if let Some(align) = node.get("verticalAlign").and_then(Value::as_str) {
            style.push_str(&style_attribute(&Map::from_iter([("verticalAlign".to_string(), json!(align))])));
        }
        let _ = write!(self.out, " style=\"{}\">", escape(&style));
        self.images.push(target);
    }

    fn element(&mut self, tag: &str, node: &Value) {
        let _ = write!(self.out, "<{tag}");
        if let Some(data) = node.get("data").and_then(Value::as_object) {
            for (key, value) in data {
                let Some(value) = value.as_str() else { continue };
                let name = kebab(key);
                if name.is_empty() || name.contains(|c: char| c.is_whitespace() || "\"'<>/=".contains(c)) {
                    continue;
                }
                let _ = write!(self.out, " data-sc-{}=\"{}\"", name.trim_start_matches('-'), escape(value));
            }
        }
        if tag == "a" {
            let href = string(node, "href");
            // A link to another entry (`?query=…`) is `#`, which the pop-up follows by its text.
            let outside = href.starts_with("https://") || href.starts_with("http://");
            let _ = write!(self.out, " href=\"{}\"", if outside { escape(href) } else { "#".into() });
            if !outside && string(node, "lang").is_empty() {
                let _ = write!(self.out, " lang=\"{}\"", escape(self.language));
            }
        }
        for name in ["lang", "title"] {
            let value = string(node, name);
            if !value.is_empty() {
                let _ = write!(self.out, " {name}=\"{}\"", escape(value));
            }
        }
        for (key, name) in [("colSpan", "colspan"), ("rowSpan", "rowspan")] {
            if let Some(n) = node.get(key).and_then(Value::as_u64) {
                let _ = write!(self.out, " {name}=\"{n}\"");
            }
        }
        if tag == "details" && node.get("open").and_then(Value::as_bool) == Some(true) {
            self.out.push_str(" open");
        }
        if let Some(style) = node.get("style").and_then(Value::as_object) {
            let style = style_attribute(style);
            if !style.is_empty() {
                let _ = write!(self.out, " style=\"{}\"", escape(&style));
            }
        }
        self.out.push('>');
        if tag == "br" {
            return;
        }
        if let Some(content) = node.get("content") {
            self.content(content);
        }
        let _ = write!(self.out, "</{tag}>");
    }

    /// Structured content: text, a list of contents, or an element.
    fn content(&mut self, node: &Value) {
        match node {
            Value::String(text) => self.text(text),
            Value::Array(items) => items.iter().for_each(|item| self.content(item)),
            Value::Object(_) => match string(node, "tag") {
                "img" => self.image(node),
                tag if TAGS.contains(&tag) => self.element(tag, node),
                // Not an element this knows: what it holds, as a definition would be read.
                _ => self.definition(node),
            },
            _ => {}
        }
    }

    /// One definition of a term bank's list.
    fn definition(&mut self, node: &Value) {
        match node {
            Value::Object(_) => match string(node, "type") {
                "image" => self.image(node),
                "text" => self.text(string(node, "text")),
                _ => {
                    if let Some(content) = node.get("content") {
                        self.content(content);
                    }
                }
            },
            // A deinflection row (`[term, rules]`) defines nothing.
            Value::Array(_) => {}
            other => self.content(other),
        }
    }

    /// A glossary's `content`: a term bank's list of definitions, or one text.
    fn glossary(&mut self, content: &Value) {
        match content {
            Value::Array(items) if items.len() > 1 => {
                self.out.push_str("<ul>");
                for item in items {
                    self.out.push_str("<li>");
                    self.definition(item);
                    self.out.push_str("</li>");
                }
                self.out.push_str("</ul>");
            }
            Value::Array(items) => items.iter().for_each(|item| self.definition(item)),
            // MDict's entries are HTML of their own. The pop-up sanitizes what it draws; here
            // only a text that is plainly markup is passed through as it.
            Value::String(text) if text.trim_start().starts_with('<') => self.out.push_str(text),
            other => self.definition(other),
        }
    }
}

/// Dictionaries' own stylesheets (`dictionaryStyles`), by dictionary.
pub type Styles = HashMap<String, String>;

/// A dictionary's styles, kept to its own definitions by nesting, as Yomitan's API sends them.
fn scoped_style(dictionary: &str, styles: &Styles) -> String {
    match styles.get(dictionary) {
        Some(css) if !css.trim().is_empty() && !css.to_ascii_lowercase().contains("</style") => {
            let name = dictionary.replace('\\', "\\\\").replace('"', "\\\"");
            // `<` never occurs in the name inside a `<style>`: it would start no tag, but keep it out.
            format!("<style>.yomitan-glossary [data-dictionary=\"{}\"] {{{css}}}</style>", name.replace('<', "\\3c "))
        }
        _ => String::new(),
    }
}

/// Tags as a reader reads them: without the bare sense numbers JMdict puts among them.
fn tags(text: &str) -> impl Iterator<Item = &str> {
    text.split_whitespace().filter(|tag| !tag.chars().all(|c| c.is_ascii_digit()))
}

// ---------------------------------------------------------------- pitch accents

/// A reading split into morae: a small kana belongs to the one before it.
fn morae(reading: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for c in reading.chars() {
        match out.last_mut() {
            Some(last) if "ァィゥェォャュョヮぁぃぅぇぉゃゅょゎ".contains(c) => last.push(c),
            _ => out.push(c.to_string()),
        }
    }
    out
}

/// The downstep drawn over a reading: a line over the high morae, turned down where it drops.
fn pitch_html(reading: &str, position: u64) -> String {
    const LINE: &str = "display:inline-block;position:relative;border-top:0.1em solid currentColor;";
    let mut out = String::from("<span style=\"display:inline;\">");
    for (i, mora) in morae(reading).iter().enumerate() {
        let i = i as u64;
        // 0 never drops; 1 drops after the first mora; n is high from the second to the nth.
        let high = match position {
            0 => i > 0,
            1 => i == 0,
            n => i > 0 && i < n,
        };
        let drop = position > 0 && i + 1 == position;
        let style = match (high, drop) {
            (true, true) => {
                format!("{LINE}border-right:0.1em solid currentColor;padding-right:0.1em;margin-right:0.1em;")
            }
            (true, false) => LINE.into(),
            _ => "display:inline-block;position:relative;border-top:0.1em solid transparent;".into(),
        };
        let _ = write!(out, "<span style=\"{style}\">{}</span>", escape(mora));
    }
    let _ = write!(out, "</span> [{position}]");
    out
}

fn pitches_html(entry: &Value, reading: &str) -> String {
    let mut seen = Vec::new();
    for pitch in list(entry, "pitches") {
        for position in list(pitch, "pitchPositions").iter().filter_map(Value::as_u64) {
            if !seen.contains(&position) {
                seen.push(position);
            }
        }
    }
    match seen.as_slice() {
        [] => String::new(),
        [one] => pitch_html(reading, *one),
        many => {
            format!(
                "<ol>{}</ol>",
                many.iter().map(|p| format!("<li>{}</li>", pitch_html(reading, *p))).collect::<String>()
            )
        }
    }
}

fn frequencies_html(entry: &Value) -> String {
    let mut rows = String::new();
    for dictionary in list(entry, "frequencies") {
        for value in list(dictionary, "frequencies") {
            let shown = match string(value, "displayValue") {
                "" => value.get("value").map(Value::to_string).unwrap_or_default(),
                shown => shown.to_string(),
            };
            let _ = write!(rows, "<li>{}: {}</li>", escape(string(dictionary, "dictionary")), escape(&shown));
        }
    }
    if rows.is_empty() {
        String::new()
    } else {
        format!("<ul style=\"text-align: left;\">{rows}</ul>")
    }
}

// ---------------------------------------------------------------- /ankiFields

/// A lookup's entries as `/ankiFields` gives them, and each entry's images in document order.
pub struct Rendered {
    pub fields: Vec<Value>,
    pub images: Vec<Vec<DictionaryMediaTarget>>,
}

/// `popupJson`'s headwords as entries. `media`: the answer will carry the images' files.
pub fn entries(popup: &Value, styles: &Styles, language: &str, media: bool) -> Rendered {
    let mut rendered = Rendered { fields: Vec::new(), images: Vec::new() };
    for entry in popup.as_array().into_iter().flatten() {
        let expression = string(entry, "expression");
        let reading = string(entry, "reading");
        let mut images = Vec::new();
        let mut html = String::from("<div style=\"text-align: left;\" class=\"yomitan-glossary\"><ol>");
        let mut all_tags: Vec<&str> = Vec::new();
        let mut dictionaries: Vec<&str> = Vec::new();
        for glossary in list(entry, "glossaries") {
            let dictionary = string(glossary, "dictionary");
            let definition_tags: Vec<&str> = tags(string(glossary, "definitionTags")).collect();
            // The dictionary is named once, on the first of its definitions.
            let named = dictionaries.last() == Some(&dictionary);
            let label: Vec<&str> = definition_tags.iter().copied().chain((!named).then_some(dictionary)).collect();
            for tag in tags(string(glossary, "termTags")).chain(definition_tags.iter().copied()) {
                if !all_tags.contains(&tag) {
                    all_tags.push(tag);
                }
            }
            let _ = write!(html, "<li data-dictionary=\"{}\">", escape(dictionary));
            if !label.is_empty() {
                let _ = write!(html, "<i>({})</i> ", escape(&label.join(", ")));
            }
            let mut definitions =
                Definitions { dictionary, language, media, images: &mut images, out: String::from("<span>") };
            definitions.glossary(glossary.get("content").unwrap_or(&Value::Null));
            html.push_str(&definitions.out);
            html.push_str("</span></li>");
            if !dictionaries.contains(&dictionary) {
                html.push_str(&scoped_style(dictionary, styles));
            }
            dictionaries.push(dictionary);
        }
        html.push_str("</ol></div>");
        let conjugation: Vec<&str> = list(entry, "deinflectionTrace")
            .iter()
            .map(|step| string(step, "name"))
            .filter(|name| !name.is_empty())
            .collect();
        rendered.fields.push(json!({
            "expression": expression,
            "reading": reading,
            "glossary": html,
            "dictionary": dictionaries.first().copied().unwrap_or(""),
            "frequencies": frequencies_html(entry),
            "pitch-accents": pitches_html(entry, if reading.is_empty() { expression } else { reading }),
            "part-of-speech": "",
            "tags": all_tags.join(", "),
            "conjugation": conjugation.join(" « "),
            "audio": "",
            "sentence": "",
            "sentence-furigana": "",
        }));
        rendered.images.push(images);
    }
    rendered
}

#[cfg(test)]
mod tests {
    use super::*;

    fn glossary(content: Value) -> (String, Vec<DictionaryMediaTarget>) {
        let popup = json!([{ "expression": "猫", "reading": "ねこ", "glossaries": [
            { "dictionary": "D", "content": content, "definitionTags": "", "termTags": "" }] }]);
        let mut rendered = entries(&popup, &Styles::new(), "ja", true);
        (rendered.fields[0]["glossary"].as_str().unwrap().to_string(), rendered.images.remove(0))
    }

    #[test]
    fn words_become_tokens_with_the_text_between_them() {
        // 𠮟 is two UTF-16 units, as Fushi (Dart) counts.
        let text = "𠮟られた。猫";
        let answer = json!({ "tokens": [[[0, 5, ["𠮟る"]], [6, 1, ["猫"]]]] });
        let chunk = &tokenize(text, &answer).unwrap()[0];
        let texts: Vec<&str> =
            chunk["content"].as_array().unwrap().iter().map(|t| t[0]["text"].as_str().unwrap()).collect();
        assert_eq!(texts, ["𠮟られた", "。", "猫"]);
        assert_eq!(chunk["content"][0][0]["headwords"][0][0]["term"], "𠮟る");
        assert_eq!(chunk["content"][0][0]["headwords"][0][0]["sources"][0]["originalText"], "𠮟られた");
        assert!(chunk["content"][1][0].get("headwords").is_none());
    }

    #[test]
    fn a_word_list_that_does_not_fit_the_text_is_not_trusted() {
        assert!(tokenize("猫", &json!({ "tokens": null })).is_none());
        let chunk =
            &tokenize("猫だ", &json!({ "tokens": [[[1, 9, ["x"]], [0, 1, ["猫"]], [0, 1, ["猫"]]]] })).unwrap()[0];
        assert_eq!(chunk["content"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn structured_content_keeps_yomitans_names_and_drops_what_could_load_or_run() {
        let (html, _) = glossary(json!([{ "type": "structured-content", "content": {
            "tag": "ul", "data": { "content": "glossary" }, "lang": "en",
            "style": { "listStyleType": "circle", "background": "url(http://x/)", "position": "fixed", "color": "red;x:y" },
            "content": [{ "tag": "li", "content": "a < b" }, { "tag": "script", "content": "boom()" }] } }]));
        assert!(html.contains(
            "<ul data-sc-content=\"glossary\" lang=\"en\" style=\"list-style-type:circle;\"><li>a &lt; b</li>boom()</ul>"
        ), "{html}");
        assert!(!html.contains("<script") && !html.contains("url("));
    }

    #[test]
    fn cross_references_are_links_the_pop_up_follows() {
        let (html, _) = glossary(json!([{ "type": "structured-content", "content": [
            { "tag": "a", "href": "?query=犬&wildcards=off", "content": "犬" },
            { "tag": "a", "href": "https://example.test/?a=1&b=2", "content": "web" },
            { "tag": "a", "href": "javascript:alert(1)", "content": "no" }] }]));
        assert!(html.contains("<a href=\"#\" lang=\"ja\">犬</a>"));
        assert!(html.contains("<a href=\"https://example.test/?a=1&amp;b=2\">web</a>"));
        assert!(!html.contains("javascript:"));
    }

    #[test]
    fn plain_definitions_are_listed_and_images_collected_in_order() {
        let (html, images) = glossary(json!(["cat", { "type": "image", "path": "img/a.PNG", "width": 2 }, "x\ny"]));
        assert!(html.contains("<ul><li>cat</li><li><img src=\"kimochi_fushi_"));
        assert!(html.contains("<li>x<br>y</li>"));
        assert_eq!(images, [DictionaryMediaTarget { dictionary: "D".into(), path: "img/a.PNG".into() }]);
        assert!(media_filename(&images[0]).ends_with(".png"));
        assert!(html.contains(&media_filename(&images[0])));
    }

    #[test]
    fn an_entry_has_the_fields_the_pop_up_and_cards_read() {
        let popup = json!([{ "expression": "食べる", "reading": "たべる", "matched": "食べられなかった",
            "deinflectionTrace": [{ "name": "potential or passive" }, { "name": "negative" }, { "name": "-た" }],
            "glossaries": [
                { "dictionary": "J\"M", "content": ["to eat"], "definitionTags": "1 v1 vt", "termTags": "⭐ ichi" },
                { "dictionary": "J\"M", "content": ["to live on"], "definitionTags": "2", "termTags": "" }],
            "frequencies": [{ "dictionary": "CC100", "frequencies": [
                { "value": 173, "displayValue": "" }, { "value": 9, "displayValue": "9㋕" }] }],
            "pitches": [{ "dictionary": "NHK", "pitchPositions": [2] }, { "dictionary": "D", "pitchPositions": [2] }] }]);
        let styles = Styles::from([("J\"M".to_string(), "li { color: red }".to_string())]);
        let entry = &entries(&popup, &styles, "ja", false).fields[0];
        assert_eq!(entry["conjugation"], "potential or passive « negative « -た");
        assert_eq!(entry["tags"], "⭐, ichi, v1, vt");
        assert_eq!(entry["dictionary"], "J\"M");
        assert_eq!(entry["frequencies"], "<ul style=\"text-align: left;\"><li>CC100: 173</li><li>CC100: 9㋕</li></ul>");
        let html = entry["glossary"].as_str().unwrap();
        assert!(
            html.contains("<li data-dictionary=\"J&quot;M\"><i>(v1, vt, J&quot;M)</i> <span>to eat</span></li>"),
            "{html}"
        );
        assert!(html.contains("<li data-dictionary=\"J&quot;M\"><span>to live on</span></li>"), "{html}");
        assert_eq!(html.matches("<style>").count(), 1, "a dictionary's styles go in once");
        let pitch = entry["pitch-accents"].as_str().unwrap();
        assert!(pitch.ends_with("[2]") && pitch.matches("[2]").count() == 1, "the same accent is drawn once");
    }

    #[test]
    fn styles_cannot_close_their_element() {
        let styles = Styles::from([("D".to_string(), "a{} </STYLE><img src=x>".to_string())]);
        assert_eq!(scoped_style("D", &styles), "");
    }

    #[test]
    fn small_kana_stay_with_their_mora() {
        assert_eq!(morae("きょうしゅ"), ["きょ", "う", "しゅ"]);
        assert_eq!(morae("がっこう").len(), 4);
    }
}
