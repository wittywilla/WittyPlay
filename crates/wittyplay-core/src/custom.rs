// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A settings file is what a person writes or imports to set options the menus don't show, and to
//! make controls and presets of their own. It's JSON, it's data, and it's hostile until proven
//! otherwise: its size, depth and counts are limited before anything is looked at, and only what's
//! known here comes out of it.
//!
//! ```json
//! {
//!   "wittyplay": 1,
//!   "settings": {"display.scanlines": 0.4},
//!   "coreOptions": {"fceumm_sndquality": "High"},
//!   "controls": [{"label": "Sound", "type": "choice", "option": "fceumm_sndquality", "choices": ["Low", "High"]}],
//!   "presets": [{"name": "Crisp", "settings": {"display.scaling": "pixel"}}]
//! }
//! ```

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::{Value, json};

use crate::jsondec::{DecErr, Decoder, Tok};
use crate::settings::{
    Choice, CustomControl, Issue, Layer, MAX_CONTROL_CHOICES, MAX_CORE_OPTIONS, MAX_CUSTOM_CONTROLS, MAX_LABEL, MAX_PRESETS, OptionInfo,
    Preset, check_options, clean_value, good_option_key, good_option_value, setting_for,
};

/// The most bytes a settings file can have.
pub const MAX_CUSTOM_SIZE: usize = 256 << 10;
/// The deepest a settings file can nest.
pub const MAX_CUSTOM_DEPTH: usize = 8;
/// The most values a settings file can hold.
pub const MAX_CUSTOM_NODES: usize = 20000;
/// The longest text or name in a settings file.
pub const MAX_CUSTOM_TEXT: usize = 1024;

/// What came of reading a settings file. Errors stop it being saved. Ignored things are harmless,
/// and are shown so that nothing vanishes silently.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct CustomReport {
    /// Mistakes.
    pub errors: Vec<Issue>,
    /// Unknown things that were left out.
    pub ignored: Vec<Issue>,
}

impl CustomReport {
    /// Says the file can be saved.
    pub fn ok(&self) -> bool {
        self.errors.is_empty()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Object,
    Array,
    Str,
    Num,
    Bool,
    Null,
}

/// One value in the file, with where it began.
#[derive(Debug)]
struct Node {
    line: usize,
    col: usize,
    kind: Kind,
    keys: Vec<String>,
    fields: Vec<Node>,
    items: Vec<Node>,
    str: String,
    num: f64,
    flag: bool,
}

impl Node {
    fn new(line: usize, col: usize) -> Node {
        Node {
            line,
            col,
            kind: Kind::Null,
            keys: Vec::new(),
            fields: Vec::new(),
            items: Vec::new(),
            str: String::new(),
            num: 0.0,
            flag: false,
        }
    }

    fn field(&self, key: &str) -> Option<&Node> {
        self.keys.iter().position(|k| k == key).map(|i| &self.fields[i])
    }

    fn value(&self) -> Value {
        match self.kind {
            Kind::Str => Value::String(self.str.clone()),
            Kind::Num => json!(self.num),
            Kind::Bool => Value::Bool(self.flag),
            _ => Value::Null,
        }
    }
}

enum ReadErr {
    Dec(DecErr),
    Syntax(usize, usize, String),
    TooMuch(String),
}

impl From<DecErr> for ReadErr {
    fn from(e: DecErr) -> Self {
        ReadErr::Dec(e)
    }
}

struct Reader<'a> {
    src: &'a [u8],
    dec: Decoder<'a>,
    nodes: usize,
    lines: Vec<usize>,
}

impl Reader<'_> {
    fn where_(&self, off: usize) -> (usize, usize) {
        let (mut lo, mut hi) = (0usize, self.lines.len() - 1);
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            if self.lines[mid] <= off {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        (lo + 1, off - self.lines[lo] + 1)
    }

    /// Where the token just read began, found from where it ended.
    fn token_start(&self, end: usize) -> usize {
        if self.src.is_empty() {
            return 0;
        }
        let mut i = end.min(self.src.len());
        i = i.saturating_sub(1);
        if self.src[i] == b'"' {
            i = i.saturating_sub(1);
            while i > 0 {
                if self.src[i] == b'"' && self.src[i - 1] != b'\\' {
                    return i;
                }
                i -= 1;
            }
            return 0;
        }
        while i > 0 && !b" \t\r\n,:[{".contains(&self.src[i - 1]) {
            i -= 1;
        }
        i
    }

    fn here(&self) -> (usize, usize) {
        self.where_(self.token_start(self.dec.input_offset()))
    }

    fn read(&mut self, depth: usize) -> Result<Node, ReadErr> {
        let tok = self.dec.token()?;
        self.read_from(tok, depth)
    }

    fn read_from(&mut self, tok: Tok, depth: usize) -> Result<Node, ReadErr> {
        self.nodes += 1;
        if self.nodes > MAX_CUSTOM_NODES {
            return Err(ReadErr::TooMuch(format!("a settings file can hold {MAX_CUSTOM_NODES} values at most")));
        }
        let (line, col) = self.here();
        let mut n = Node::new(line, col);
        match tok {
            Tok::Delim(d) => {
                if depth >= MAX_CUSTOM_DEPTH {
                    return Err(ReadErr::TooMuch(format!("it nests deeper than {MAX_CUSTOM_DEPTH} levels")));
                }
                if d == b'{' {
                    n.kind = Kind::Object;
                    while self.dec.more() {
                        let Tok::Str(key) = self.dec.token()? else {
                            return Err(ReadErr::Syntax(0, 0, "expected a name".into()));
                        };
                        let (kl, kc) = self.here();
                        if key.len() > MAX_CUSTOM_TEXT {
                            return Err(ReadErr::TooMuch(format!("a name of {} characters", key.len())));
                        }
                        if n.field(&key).is_some() {
                            return Err(ReadErr::Syntax(kl, kc, format!("{} appears twice here", crate::settings::quote(&key))));
                        }
                        let mut child = self.read(depth + 1)?;
                        (child.line, child.col) = (kl, kc); // a problem with a value is shown at its name
                        n.keys.push(key);
                        n.fields.push(child);
                    }
                } else {
                    n.kind = Kind::Array;
                    while self.dec.more() {
                        let child = self.read(depth + 1)?;
                        n.items.push(child);
                    }
                }
                self.dec.token()?; // the closing bracket
            }
            Tok::Str(s) => {
                if s.len() > MAX_CUSTOM_TEXT {
                    return Err(ReadErr::TooMuch(format!("a text of {} characters", s.len())));
                }
                n.kind = Kind::Str;
                n.str = s;
            }
            Tok::Num(text) => {
                let f = text.parse::<f64>().ok().filter(|f| f.is_finite());
                let Some(f) = f else {
                    return Err(ReadErr::Syntax(line, col, "this number is out of range".into()));
                };
                n.kind = Kind::Num;
                n.num = f;
            }
            Tok::Bool(b) => {
                n.kind = Kind::Bool;
                n.flag = b;
            }
            Tok::Null => n.kind = Kind::Null,
        }
        Ok(n)
    }
}

/// Reads the file into a tree, or says where it stopped making sense.
fn parse_tree(src: &[u8]) -> Result<Node, Issue> {
    if src.len() > MAX_CUSTOM_SIZE {
        return Err(Issue {
            message: format!("This file is too large: it can be {} KB at most.", MAX_CUSTOM_SIZE >> 10),
            ..Issue::default()
        });
    }
    let mut lines = vec![0usize];
    for (i, b) in src.iter().enumerate() {
        if *b == b'\n' {
            lines.push(i + 1);
        }
    }
    let mut c = Reader { src, dec: Decoder::new(src), nodes: 0, lines };
    let issue = |line, column, message: String| Issue { line, column, message, ..Issue::default() };
    match c.read(0) {
        Ok(root) => match c.dec.token() {
            Err(DecErr::Eof) => Ok(root),
            other => {
                let mut off = c.dec.input_offset();
                if let Err(DecErr::Syntax { offset, .. }) = other {
                    off = offset;
                }
                let (l, co) = c.where_(off.saturating_sub(1));
                Err(issue(l, co, "There's something after the end of the settings.".into()))
            }
        },
        Err(ReadErr::Syntax(l, co, msg)) => Err(issue(l, co, msg)),
        Err(ReadErr::Dec(DecErr::Syntax { offset, msg })) => {
            let (l, co) = c.where_(offset.saturating_sub(1));
            if msg.contains("unexpected end") {
                return Err(issue(l, co, "The file ends before the settings do. Is a closing bracket missing?".into()));
            }
            Err(issue(l, co, format!("This isn't valid JSON here: {}", plain_json_error(&msg))))
        }
        Err(ReadErr::TooMuch(msg)) => Err(issue(0, 0, format!("This file holds too much: {msg}."))),
        Err(ReadErr::Dec(DecErr::Eof)) => {
            let (l, co) = c.where_(src.len().saturating_sub(1));
            Err(issue(l, co, "The file ends before the settings do. Is a closing bracket missing?".into()))
        }
    }
}

fn plain_json_error(s: &str) -> String {
    s.strip_prefix("invalid character ").unwrap_or(s).replace("looking for beginning of value", "where a value should begin")
}

/// What checking a file knows about the game it's for: the options its core offers. `None` means it
/// isn't known, and those checks wait until a game runs.
#[derive(Debug, Clone, Default)]
pub struct CustomInput {
    /// The options the core offers.
    pub offered: Option<Vec<OptionInfo>>,
}

/// Checks a settings file and returns what can be used from it. The layer is `None` when there
/// are errors.
pub fn parse_custom(src: &[u8], input: &CustomInput) -> (Option<Layer>, CustomReport) {
    let mut rep = CustomReport::default();
    let src = src.strip_prefix(b"\xef\xbb\xbf").unwrap_or(src);
    if std::str::from_utf8(src).is_ok_and(|t| t.trim().is_empty()) {
        rep.errors.push(Issue {
            line: 1,
            column: 1,
            message: "The file is empty. Write {} for one with nothing in it.".into(),
            ..Issue::default()
        });
        return (None, rep);
    }
    let root = match parse_tree(src) {
        Ok(r) => r,
        Err(bad) => {
            rep.errors.push(bad);
            return (None, rep);
        }
    };
    if root.kind != Kind::Object {
        rep.errors.push(Issue {
            line: root.line,
            column: root.col,
            message: "A settings file is one { … } object.".into(),
            ..Issue::default()
        });
        return (None, rep);
    }
    let mut v = Check { rep: &mut rep };
    let mut l = Layer::default();
    for (i, key) in root.keys.iter().enumerate() {
        let n = &root.fields[i];
        match key.as_str() {
            "wittyplay" => {
                if n.kind != Kind::Num || n.num != 1.0 {
                    v.error_at(n, key, "The only version so far is \"wittyplay\": 1.");
                }
            }
            "name" | "description" => {
                if n.kind != Kind::Str {
                    v.error_at(n, key, "This should be text.");
                }
            }
            "settings" => l.values = v.values(n, key),
            "coreOptions" => l.core_options = v.core_options(n, key),
            "controls" => l.controls = v.controls(n, key),
            "presets" => l.presets = v.presets(n, key),
            _ => v.ignore(n, key, "This isn't something a settings file can set, so it's ignored."),
        }
    }
    if let Some(offered) = &input.offered {
        v.check_offered(&root, &l, offered);
    }
    if !rep.ok() {
        return (None, rep);
    }
    (Some(l), rep)
}

struct Check<'a> {
    rep: &'a mut CustomReport,
}

fn issue_at(n: &Node, path: &str, msg: &str) -> Issue {
    Issue { line: n.line, column: n.col, path: path.into(), message: msg.into() }
}

fn option_text(n: &Node) -> Option<String> {
    match n.kind {
        Kind::Str => Some(n.str.clone()),
        Kind::Num => Some(format!("{}", n.num)),
        Kind::Bool => Some(if n.flag { "enabled" } else { "disabled" }.into()),
        _ => None,
    }
}

impl Check<'_> {
    fn error_at(&mut self, n: &Node, path: &str, msg: &str) {
        self.rep.errors.push(issue_at(n, path, msg));
    }

    fn ignore(&mut self, n: &Node, path: &str, msg: &str) {
        self.rep.ignored.push(issue_at(n, path, msg));
    }

    fn values(&mut self, n: &Node, path: &str) -> BTreeMap<String, Value> {
        let mut out = BTreeMap::new();
        if n.kind != Kind::Object {
            self.error_at(n, path, "This should be a { … } of setting names and values.");
            return out;
        }
        for (i, key) in n.keys.iter().enumerate() {
            let c = &n.fields[i];
            let p = format!("{path}.{key}");
            let Some(s) = setting_for(key) else {
                self.ignore(c, &p, "There's no setting with this name, so it's ignored.");
                continue;
            };
            match clean_value(s, &c.value()) {
                Ok(clean) => {
                    out.insert(key.clone(), clean);
                }
                Err(e) => self.error_at(c, &p, &format!("{} {}.", s.label, e)),
            }
        }
        out
    }

    fn core_options(&mut self, n: &Node, path: &str) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        if n.kind != Kind::Object {
            self.error_at(n, path, "This should be a { … } of option names and values.");
            return out;
        }
        if n.keys.len() > MAX_CORE_OPTIONS {
            self.error_at(n, path, &format!("That's too many core options: {MAX_CORE_OPTIONS} at most."));
            return out;
        }
        for (i, key) in n.keys.iter().enumerate() {
            let c = &n.fields[i];
            let p = format!("{path}.{key}");
            if !good_option_key(key) {
                self.error_at(c, &p, "A core option's name is letters, numbers, _ . : and - only.");
                continue;
            }
            match option_text(c) {
                Some(text) if good_option_value(&text) => {
                    out.insert(key.clone(), text);
                }
                _ => self.error_at(c, &p, "A core option's value is short text, a number, or true or false."),
            }
        }
        out
    }

    fn label(&mut self, n: Option<&Node>, path: &str, required: bool) -> String {
        let Some(n) = n else { return String::new() };
        if n.kind != Kind::Str || n.str.len() > MAX_LABEL || (required && n.str.trim().is_empty()) {
            self.error_at(n, path, &format!("This should be text of up to {MAX_LABEL} characters."));
            return String::new();
        }
        if n.str.chars().any(|r| (r as u32) < 0x20 || r as u32 == 0x7f) {
            self.error_at(n, path, "This has characters that can't be shown.");
            return String::new();
        }
        n.str.clone()
    }

    fn controls(&mut self, n: &Node, path: &str) -> Vec<CustomControl> {
        let mut out = Vec::new();
        if n.kind != Kind::Array {
            self.error_at(n, path, "This should be a [ … ] of controls.");
            return out;
        }
        if n.items.len() > MAX_CUSTOM_CONTROLS {
            self.error_at(n, path, &format!("That's too many controls: {MAX_CUSTOM_CONTROLS} at most."));
            return out;
        }
        for (i, c) in n.items.iter().enumerate() {
            let p = format!("{path}[{i}]");
            if c.kind != Kind::Object {
                self.error_at(c, &p, "A control is a { … } with a label, a type and an option.");
                continue;
            }
            let before = self.rep.errors.len();
            let mut ctl = CustomControl::default();
            if let Some(l) = c.field("label") {
                ctl.label = self.label(Some(l), &format!("{p}.label"), true);
            } else {
                self.error_at(c, &p, "This control needs a \"label\".");
            }
            ctl.help = self.label(c.field("help"), &format!("{p}.help"), false);
            match c.field("option") {
                Some(o) if o.kind == Kind::Str && good_option_key(&o.str) => ctl.option = o.str.clone(),
                o => {
                    let at = o.unwrap_or(c);
                    self.error_at(at, &format!("{p}.option"), "This control needs an \"option\": the name of the core option it sets.");
                }
            }
            let t = c.field("type");
            let Some(t) = t.filter(|t| t.kind == Kind::Str) else {
                self.error_at(c, &format!("{p}.type"), "This control needs a \"type\": \"toggle\", \"choice\" or \"slider\".");
                continue;
            };
            ctl.kind = t.str.clone();
            match t.str.as_str() {
                "toggle" => {
                    ctl.on = "enabled".into();
                    ctl.off = "disabled".into();
                    if let Some(on) = c.field("on") {
                        match option_text(on) {
                            Some(text) if good_option_value(&text) => ctl.on = text,
                            _ => self.error_at(on, &format!("{p}.on"), "This should be the option's value when on."),
                        }
                    }
                    if let Some(off) = c.field("off") {
                        match option_text(off) {
                            Some(text) if good_option_value(&text) => ctl.off = text,
                            _ => self.error_at(off, &format!("{p}.off"), "This should be the option's value when off."),
                        }
                    }
                }
                "choice" => ctl.choices = self.choice_list(c.field("choices"), c, &format!("{p}.choices")),
                "slider" => {
                    if let Some(list) = c.field("values") {
                        ctl.choices = self.choice_list(Some(list), c, &format!("{p}.values"));
                    } else if let Some(list) = c.field("choices") {
                        ctl.choices = self.choice_list(Some(list), c, &format!("{p}.choices"));
                    } else {
                        ctl.choices = self.slider_range(c, &p);
                    }
                }
                _ => self.error_at(t, &format!("{p}.type"), "The type is \"toggle\", \"choice\" or \"slider\"."),
            }
            for (j, key) in c.keys.iter().enumerate() {
                match key.as_str() {
                    "label" | "help" | "type" | "option" | "on" | "off" | "choices" | "values" | "min" | "max" | "step" => {}
                    _ => self.ignore(&c.fields[j], &format!("{p}.{key}"), "A control has no such part, so it's ignored."),
                }
            }
            if self.rep.errors.len() == before {
                out.push(ctl);
            }
        }
        out
    }

    fn choice_list(&mut self, n: Option<&Node>, owner: &Node, path: &str) -> Vec<Choice> {
        let Some(n) = n else {
            self.error_at(owner, path, "This control needs a list of values.");
            return Vec::new();
        };
        if n.kind != Kind::Array || n.items.is_empty() || n.items.len() > MAX_CONTROL_CHOICES {
            self.error_at(n, path, &format!("This should be a [ … ] of 1 to {MAX_CONTROL_CHOICES} values."));
            return Vec::new();
        }
        let mut out = Vec::with_capacity(n.items.len());
        for (i, it) in n.items.iter().enumerate() {
            let p = format!("{path}[{i}]");
            if it.kind == Kind::Object {
                let text = it.field("value").and_then(option_text).filter(|t| good_option_value(t));
                let Some(text) = text else {
                    self.error_at(it, &p, "This should have a \"value\", and can have a \"label\".");
                    continue;
                };
                let mut lab = self.label(it.field("label"), &format!("{p}.label"), false);
                if lab.is_empty() {
                    lab = text.clone();
                }
                out.push(Choice { value: text, label: lab });
                continue;
            }
            match option_text(it) {
                Some(text) if good_option_value(&text) => out.push(Choice { value: text.clone(), label: text }),
                _ => self.error_at(it, &p, "This should be the option's value: short text or a number."),
            }
        }
        out
    }

    fn slider_range(&mut self, c: &Node, p: &str) -> Vec<Choice> {
        let (lo, hi, st) = (c.field("min"), c.field("max"), c.field("step"));
        let (Some(lo), Some(hi)) = (lo.filter(|n| n.kind == Kind::Num), hi.filter(|n| n.kind == Kind::Num)) else {
            self.error_at(c, p, "A slider needs a \"values\" list, or a \"min\" and \"max\".");
            return Vec::new();
        };
        let mut step = 1.0;
        if let Some(st) = st {
            if st.kind != Kind::Num || st.num <= 0.0 {
                self.error_at(st, &format!("{p}.step"), "The step is a number above 0.");
                return Vec::new();
            }
            step = st.num;
        }
        let count = (hi.num - lo.num) / step + 1.0;
        if hi.num < lo.num || count > MAX_CONTROL_CHOICES as f64 {
            self.error_at(c, p, &format!("From min to max by step has to come to {MAX_CONTROL_CHOICES} values at most."));
            return Vec::new();
        }
        let n = (count + 1e-9) as usize;
        (0..n)
            .map(|i| {
                let text = format!("{}", lo.num + i as f64 * step);
                Choice { value: text.clone(), label: text }
            })
            .collect()
    }

    fn presets(&mut self, n: &Node, path: &str) -> Vec<Preset> {
        let mut out = Vec::new();
        if n.kind != Kind::Array {
            self.error_at(n, path, "This should be a [ … ] of presets.");
            return out;
        }
        if n.items.len() > MAX_PRESETS {
            self.error_at(n, path, &format!("That's too many presets: {MAX_PRESETS} at most."));
            return out;
        }
        let mut seen: Vec<String> = Vec::new();
        for (i, c) in n.items.iter().enumerate() {
            let p = format!("{path}[{i}]");
            if c.kind != Kind::Object {
                self.error_at(c, &p, "A preset is a { … } with a name.");
                continue;
            }
            let mut pr = Preset::default();
            if let Some(name) = c.field("name") {
                pr.name = self.label(Some(name), &format!("{p}.name"), true);
            } else {
                self.error_at(c, &p, "This preset needs a \"name\".");
            }
            if seen.contains(&pr.name) && !pr.name.is_empty() {
                self.error_at(c, &p, &format!("There are two presets named {}.", crate::settings::quote(&pr.name)));
            }
            seen.push(pr.name.clone());
            pr.description = self.label(c.field("description"), &format!("{p}.description"), false);
            if let Some(s) = c.field("settings") {
                pr.values = self.values(s, &format!("{p}.settings"));
            }
            if let Some(s) = c.field("coreOptions") {
                pr.core_options = self.core_options(s, &format!("{p}.coreOptions"));
            }
            for (j, key) in c.keys.iter().enumerate() {
                match key.as_str() {
                    "name" | "description" | "settings" | "coreOptions" => {}
                    _ => self.ignore(&c.fields[j], &format!("{p}.{key}"), "A preset has no such part, so it's ignored."),
                }
            }
            out.push(pr);
        }
        out
    }

    /// Lists what the core won't take, at the lines it's written on.
    fn check_offered(&mut self, root: &Node, l: &Layer, offered: &[OptionInfo]) {
        let at = |key: &str| -> &Node { root.field("coreOptions").and_then(|co| co.field(key)).unwrap_or(root) };
        for iss in check_options(&l.core_options, offered) {
            let key = iss.path.strip_prefix("coreOptions.").unwrap_or(&iss.path).to_string();
            let msg = format!("{}.", upper_first(&iss.message));
            self.rep.ignored.push(issue_at(at(&key), &iss.path, &msg));
        }
        let known: Vec<&str> = offered.iter().map(|o| o.key.as_str()).collect();
        if let Some(c) = root.field("controls") {
            for (i, ctl) in l.controls.iter().enumerate() {
                if !known.contains(&ctl.option.as_str()) && i < c.items.len() {
                    let msg =
                        format!("This core has no option {}, so this control won't show for it.", crate::settings::quote(&ctl.option));
                    self.rep.ignored.push(issue_at(&c.items[i], &format!("controls[{i}].option"), &msg));
                }
            }
        }
    }
}

fn upper_first(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) if f.is_ascii() => f.to_ascii_uppercase().to_string() + c.as_str(),
        _ => s.to_string(),
    }
}

impl Layer {
    /// Turns a layer back into the text of a settings file.
    pub fn document(&self) -> String {
        #[derive(Serialize)]
        struct Doc<'a> {
            wittyplay: u32,
            #[serde(flatten)]
            layer: &'a Layer,
        }
        serde_json::to_string_pretty(&Doc { wittyplay: 1, layer: self }).unwrap_or_else(|_| "{\"wittyplay\": 1}".into())
    }
}
