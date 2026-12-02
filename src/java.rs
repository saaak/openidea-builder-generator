//! A lightweight Java source scanner: just enough to find classes and records,
//! their instance fields, constructors and setters — without a language server.
//!
//! Comments, string/char literals and text blocks are masked to spaces first
//! (newlines kept), so brace matching and keyword scans never see code inside
//! them. All spans are char indices into the masked buffer; `byte_of` maps them
//! back to byte offsets in the original text.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Class,
    Record,
    Interface,
    Enum,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    pub name: String,
    /// Verbatim type text, e.g. `Map<String, List<Integer>>` or `int[]`.
    pub ty: String,
    pub is_static: bool,
    pub is_final: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Param {
    pub name: String,
    pub ty: String,
}

#[derive(Clone, Debug)]
pub struct Method {
    pub name: String,
    pub params: Vec<Param>,
    pub is_static: bool,
}

#[derive(Clone, Debug)]
pub struct ClassInfo {
    pub kind: Kind,
    pub name: String,
    /// Verbatim type parameters, e.g. `<T extends Comparable<T>>`, or "".
    pub type_params: String,
    /// Char index of the `class`/`record` keyword.
    pub decl_start: usize,
    /// Char indices of the body `{` and its matching `}`.
    pub body: (usize, usize),
    /// Record header components, as final fields.
    pub components: Vec<Field>,
    /// Instance fields declared in the body (static ones excluded).
    pub fields: Vec<Field>,
    pub constructors: Vec<Vec<Param>>,
    pub methods: Vec<Method>,
    /// Names of classes declared directly inside this one.
    pub inner_classes: Vec<String>,
    /// Whether this class is declared inside another class's body.
    pub is_nested: bool,
}

impl ClassInfo {
    /// The fields a builder works on: record components, or body fields.
    pub fn builder_fields(&self) -> &[Field] {
        if self.kind == Kind::Record { &self.components } else { &self.fields }
    }

    /// A setter (`setXxx`, one parameter, not static) for `field`, JavaBeans style.
    pub fn setter_for(&self, field: &str) -> Option<&str> {
        self.methods.iter().find_map(|m| {
            if m.is_static || m.params.len() != 1 || !m.name.starts_with("set") || m.name.len() <= 3 {
                return None;
            }
            let suffix = &m.name[3..];
            if !suffix.chars().next().is_some_and(char::is_uppercase) {
                return None;
            }
            (decapitalize(suffix) == field).then_some(m.name.as_str())
        })
    }
}

/// JavaBeans `Introspector.decapitalize`: `URL` stays `URL`, `Name` becomes `name`.
pub fn decapitalize(s: &str) -> String {
    let mut chars = s.chars();
    let Some(first) = chars.next() else { return s.to_owned() };
    match chars.next() {
        Some(second) if first.is_uppercase() && second.is_uppercase() => s.to_owned(),
        Some(second) => first.to_lowercase().chain(std::iter::once(second)).chain(chars).collect(),
        None => first.to_lowercase().collect(),
    }
}

/// Uppercase the first character, keep the rest (`name` → `Name`, `uRL` → `URL`).
pub fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(a) => a.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

/// Type text without any whitespace, for comparing field and parameter types.
pub fn normalize_type(ty: &str) -> String {
    ty.chars().filter(|c| !c.is_whitespace()).collect()
}

/// The type-argument form of a type-parameter declaration: `<T extends
/// Number, U extends Comparable<U>>` → `<T, U>`. Declarations keep bounds;
/// type references (return types, variable types) must use names only.
pub fn type_param_args(decl: &str) -> String {
    let Some(inner) = decl.strip_prefix('<').and_then(|s| s.strip_suffix('>')) else {
        return String::new();
    };
    let chars: Vec<char> = inner.chars().collect();
    let mut names = Vec::new();
    let mut depth = 0usize;
    let mut start = 0;
    let mut i = 0;
    let mut flush = |s: usize, e: usize, names: &mut Vec<String>| {
        let mut j = s;
        // Skip annotations on the parameter.
        loop {
            while j < e && chars[j].is_whitespace() {
                j += 1;
            }
            if j < e && chars[j] == '@' {
                j += 1;
                while j < e && (chars[j].is_alphanumeric() || chars[j] == '_' || chars[j] == '.') {
                    j += 1;
                }
                let mut k = j;
                while k < e && chars[k].is_whitespace() {
                    k += 1;
                }
                if k < e && chars[k] == '(' {
                    let mut d = 1;
                    k += 1;
                    while k < e && d > 0 {
                        match chars[k] {
                            '(' => d += 1,
                            ')' => d -= 1,
                            _ => {}
                        }
                        k += 1;
                    }
                    j = k;
                }
                continue;
            }
            break;
        }
        let mut k = j;
        while k < e && (chars[k].is_alphanumeric() || chars[k] == '_' || chars[k] == '$') {
            k += 1;
        }
        if k > j {
            names.push(chars[j..k].iter().collect());
        }
    };
    while i < chars.len() {
        match chars[i] {
            '<' | '(' | '[' => depth += 1,
            '>' | ')' | ']' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                flush(start, i, &mut names);
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    flush(start, chars.len(), &mut names);
    if names.is_empty() { String::new() } else { format!("<{}>", names.join(", ")) }
}

pub struct Source {
    pub text: String,
    masked: Vec<char>,
    /// Char index → byte offset; one extra entry for the end of the text.
    byte_of: Vec<usize>,
    pub classes: Vec<ClassInfo>,
    /// Verbatim `package x.y;` statement, if any.
    pub package: Option<String>,
    /// Verbatim import statements, in order.
    pub imports: Vec<String>,
}

impl Source {
    pub fn parse(text: &str) -> Source {
        let masked = mask(text);
        let byte_of = text.char_indices().map(|(i, _)| i).chain(std::iter::once(text.len())).collect();
        let mut src = Source {
            text: text.to_owned(),
            masked,
            byte_of,
            classes: Vec::new(),
            package: None,
            imports: Vec::new(),
        };
        src.scan_declarations();
        src.scan_package_and_imports();
        for i in 0..src.classes.len() {
            src.parse_members(i);
        }
        src.link_inner_classes();
        src
    }

    /// Original text of a char span.
    pub fn verbatim(&self, span: (usize, usize)) -> &str {
        &self.text[self.byte_of[span.0]..self.byte_of[span.1]]
    }

    pub fn byte_of(&self, char_index: usize) -> usize {
        self.byte_of[char_index.min(self.byte_of.len() - 1)]
    }

    /// Char index of the char at (or just before) a byte offset.
    pub fn char_at_byte(&self, byte: usize) -> usize {
        match self.byte_of.binary_search(&byte) {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        }
    }

    /// The innermost class whose declaration and body contain the byte offset;
    /// the first class of the file when the offset is outside every class.
    pub fn class_at(&self, byte: usize) -> Option<&ClassInfo> {
        let at = self.char_at_byte(byte);
        self.classes
            .iter()
            .filter(|c| c.decl_start <= at && at <= c.body.1)
            .min_by_key(|c| c.body.1 - c.body.0)
            .or_else(|| self.classes.first())
    }

    /// A class named `name` declared directly inside `parent` (not deeper).
    pub fn inner_class(&self, parent: &ClassInfo, name: &str) -> Option<&ClassInfo> {
        self.classes.iter().find(|c| {
            c.name == name
                && parent.body.0 < c.body.0
                && c.body.1 < parent.body.1
                && !self.classes.iter().any(|o| {
                    o.body.0 < c.body.0
                        && c.body.1 < o.body.1
                        && parent.body.0 < o.body.0
                        && o.body.1 < parent.body.1
                })
        })
    }

    // -- scanning ----------------------------------------------------------

    fn scan_declarations(&mut self) {
        let m = &self.masked;
        let n = m.len();
        let mut i = 0;
        while i < n {
            if !ident_start(m[i]) {
                i += 1;
                continue;
            }
            let (word, next) = read_ident(m, i);
            let kind = match word.as_str() {
                "class" => Some(Kind::Class),
                "record" => Some(Kind::Record),
                "interface" => Some(Kind::Interface),
                "enum" => Some(Kind::Enum),
                _ => None,
            };
            if let Some(kind) = kind {
                if let Some(c) = self.parse_decl(kind, i, next) {
                    self.classes.push(c);
                }
            }
            i = next;
        }
    }

    fn parse_decl(&self, kind: Kind, keyword: usize, after_keyword: usize) -> Option<ClassInfo> {
        let m = &self.masked;
        let n = m.len();
        // Not `Foo.class` or `@interface`.
        let mut p = keyword;
        while p > 0 && m[p - 1].is_whitespace() {
            p -= 1;
        }
        if p > 0 && matches!(m[p - 1], '.' | '@') {
            return None;
        }
        let mut j = skip_ws(m, after_keyword, n);
        let (name, k) = read_ident_checked(m, j)?;
        j = skip_ws(m, k, n);
        // Type parameters.
        let mut type_params = String::new();
        if j < n && m[j] == '<' {
            let close = match_angle(m, j, n)?;
            type_params = self.verbatim((j, close + 1)).to_owned();
            j = skip_ws(m, close + 1, n);
        }
        // Record components.
        let mut components = Vec::new();
        if kind == Kind::Record && j < n && m[j] == '(' {
            let close = match_pair(m, j, '(', ')', n)?;
            components = self
                .parse_params(j + 1, close)
                .into_iter()
                .map(|p| Field { name: p.name, ty: p.ty, is_static: false, is_final: true })
                .collect();
            j = skip_ws(m, close + 1, n);
        }
        // The body `{`: skip extends/implements clauses, generics and
        // annotation arguments (balanced parens) on the way.
        let mut paren = 0usize;
        let mut angle = 0usize;
        let mut body_start = None;
        while j < n {
            match m[j] {
                '(' => paren += 1,
                ')' => paren = paren.saturating_sub(1),
                '<' if paren == 0 => angle += 1,
                '>' if paren == 0 => angle = angle.saturating_sub(1),
                '{' if paren == 0 && angle == 0 => {
                    body_start = Some(j);
                    break;
                }
                ';' if paren == 0 && angle == 0 => return None,
                _ => {}
            }
            j += 1;
        }
        let b0 = body_start?;
        let b1 = match_pair(m, b0, '{', '}', n)?;
        Some(ClassInfo {
            kind,
            name,
            type_params,
            decl_start: keyword,
            body: (b0, b1),
            components,
            fields: Vec::new(),
            constructors: Vec::new(),
            methods: Vec::new(),
            inner_classes: Vec::new(),
            is_nested: false,
        })
    }

    fn scan_package_and_imports(&mut self) {
        let m = &self.masked;
        let n = m.len();
        let mut depth = 0usize;
        let mut i = 0;
        while i < n {
            match m[i] {
                '{' => depth += 1,
                '}' => depth = depth.saturating_sub(1),
                c if ident_start(c) => {
                    let (word, next) = read_ident(m, i);
                    if depth == 0 && matches!(word.as_str(), "package" | "import") {
                        if let Some(semi) = m[next..n].iter().position(|&c| c == ';') {
                            let stmt = self.verbatim((i, next + semi + 1)).trim().to_owned();
                            if word == "package" {
                                self.package = Some(stmt);
                            } else {
                                self.imports.push(stmt);
                            }
                            i = next + semi + 1;
                            continue;
                        }
                    }
                    i = next;
                    continue;
                }
                _ => {}
            }
            i += 1;
        }
    }

    fn link_inner_classes(&mut self) {
        let mut parents: Vec<Option<usize>> = Vec::with_capacity(self.classes.len());
        for (i, d) in self.classes.iter().enumerate() {
            let parent = self
                .classes
                .iter()
                .enumerate()
                .filter(|(j, c)| *j != i && c.body.0 < d.body.0 && d.body.1 < c.body.1)
                .min_by_key(|(_, c)| c.body.1 - c.body.0)
                .map(|(j, _)| j);
            parents.push(parent);
        }
        let names: Vec<(usize, String)> = parents
            .iter()
            .enumerate()
            .filter_map(|(i, p)| p.map(|p| (p, self.classes[i].name.clone())))
            .collect();
        for (i, p) in parents.iter().enumerate() {
            self.classes[i].is_nested = p.is_some();
        }
        for (p, name) in names {
            self.classes[p].inner_classes.push(name);
        }
    }

    // -- members -----------------------------------------------------------

    fn parse_members(&mut self, class_index: usize) {
        let (b0, b1) = self.classes[class_index].body;
        let kind = self.classes[class_index].kind;
        let class_name = self.classes[class_index].name.clone();
        let m = &self.masked;
        let mut start = b0 + 1;
        if kind == Kind::Enum {
            // Skip the constants, up to the first `;` at member level.
            start = skip_enum_constants(m, start, b1);
        }
        let mut fields = Vec::new();
        let mut constructors = Vec::new();
        let mut methods = Vec::new();
        let mut i = start;
        let mut seg = start;
        while i < b1 {
            match m[i] {
                '{' => {
                    let close = match_pair(m, i, '{', '}', b1).unwrap_or(b1 - 1);
                    // An initializer's brace (`= {…}`, `new int[]{…}`) stays
                    // inside the member; a method/class body starts a new one.
                    let prev = prev_significant(m, i, start);
                    if matches!(prev, Some('=' | ',' | ']')) {
                        i = close + 1;
                    } else {
                        self.parse_segment(seg, i, &class_name, &mut fields, &mut constructors, &mut methods);
                        i = close + 1;
                        seg = i;
                    }
                }
                ';' => {
                    self.parse_segment(seg, i, &class_name, &mut fields, &mut constructors, &mut methods);
                    i += 1;
                    seg = i;
                }
                '(' => i = match_pair(m, i, '(', ')', b1).map_or(i + 1, |c| c + 1),
                '[' => i = match_pair(m, i, '[', ']', b1).map_or(i + 1, |c| c + 1),
                _ => i += 1,
            }
        }
        let c = &mut self.classes[class_index];
        if kind == Kind::Record {
            // A record's instance state is exactly its components.
            c.fields = Vec::new();
        } else {
            c.fields = fields.into_iter().filter(|f| !f.is_static).collect();
        }
        c.constructors = constructors;
        c.methods = methods;
    }

    /// One member: `[a, b)` is the text before its `;` or body `{`.
    fn parse_segment(
        &self,
        a: usize,
        b: usize,
        class_name: &str,
        fields: &mut Vec<Field>,
        constructors: &mut Vec<Vec<Param>>,
        methods: &mut Vec<Method>,
    ) {
        let m = &self.masked;
        let mut i = skip_ws(m, a, b);
        if i >= b {
            return;
        }
        let (mods, mut i2) = skip_modifiers(m, i, b);
        i = i2;
        if i >= b {
            return; // e.g. a `static { … }` initializer
        }
        // Generic method/constructor type parameters: `<T> T foo(…)`.
        if m[i] == '<' {
            if let Some(close) = match_angle(m, i, b) {
                i = skip_ws(m, close + 1, b);
            }
        }
        let Some((tspan, after_type)) = parse_type(m, i, b) else { return };
        i2 = skip_ws(m, after_type, b);
        // Constructor: the "type" is the class name, followed by `(`.
        if i2 < b && m[i2] == '(' {
            let name = self.verbatim(tspan);
            if name == class_name {
                if let Some(close) = match_pair(m, i2, '(', ')', b) {
                    constructors.push(self.parse_params(i2 + 1, close));
                }
            }
            return;
        }
        let Some((member, mut k)) = read_ident_checked(m, i2) else { return };
        // C-style array declarators: `int a[]`.
        let mut extra = String::new();
        loop {
            k = skip_ws(m, k, b);
            if k < b && m[k] == '[' {
                if let Some(close) = match_pair(m, k, '[', ']', b) {
                    extra.push_str("[]");
                    k = close + 1;
                    continue;
                }
            }
            break;
        }
        k = skip_ws(m, k, b);
        if k < b && m[k] == '(' {
            // Method.
            if let Some(close) = match_pair(m, k, '(', ')', b) {
                methods.push(Method {
                    name: member,
                    params: self.parse_params(k + 1, close),
                    is_static: mods.is_static,
                });
            }
            return;
        }
        // Field declarators: `int a, b[] = …, c;`
        let base_ty = self.verbatim(tspan).to_owned();
        let mut name = member;
        loop {
            fields.push(Field {
                name: name.clone(),
                ty: format!("{base_ty}{extra}"),
                is_static: mods.is_static,
                is_final: mods.is_final,
            });
            k = skip_ws(m, k, b);
            if k < b && m[k] == '=' {
                k = skip_initializer(m, k + 1, b);
            }
            k = skip_ws(m, k, b);
            if k >= b || m[k] != ',' {
                break;
            }
            k = skip_ws(m, k + 1, b);
            let Some((next_name, mut k2)) = read_ident_checked(m, k) else { break };
            extra = String::new();
            loop {
                k2 = skip_ws(m, k2, b);
                if k2 < b && m[k2] == '[' {
                    if let Some(close) = match_pair(m, k2, '[', ']', b) {
                        extra.push_str("[]");
                        k2 = close + 1;
                        continue;
                    }
                }
                break;
            }
            name = next_name;
            k = k2;
        }
    }

    /// Parameters or record components between (exclusive) parens.
    fn parse_params(&self, a: usize, b: usize) -> Vec<Param> {
        let m = &self.masked;
        let mut out = Vec::new();
        let mut depth = 0usize;
        let mut angle = 0usize;
        let mut start = a;
        let mut i = a;
        let flush = |s: usize, e: usize, out: &mut Vec<Param>| {
            let mut j = skip_ws(m, s, e);
            // Annotations and `final`.
            loop {
                if j >= e {
                    return;
                }
                if m[j] == '@' {
                    let mut k = j + 1;
                    k = skip_ws(m, k, e);
                    if let Some((_, k2)) = read_ident_checked(m, k) {
                        k = k2;
                        loop {
                            let k2 = skip_ws(m, k, e);
                            if k2 < e && m[k2] == '.' {
                                if let Some((_, k3)) = read_ident_checked(m, skip_ws(m, k2 + 1, e)) {
                                    k = k3;
                                    continue;
                                }
                            }
                            break;
                        }
                        let k2 = skip_ws(m, k, e);
                        if k2 < e && m[k2] == '(' {
                            if let Some(close) = match_pair(m, k2, '(', ')', e) {
                                k = close + 1;
                            }
                        }
                        j = skip_ws(m, k, e);
                        continue;
                    }
                    return;
                }
                if let Some((w, k)) = read_ident_checked(m, j) {
                    if w == "final" {
                        j = skip_ws(m, k, e);
                        continue;
                    }
                }
                break;
            }
            let Some((tspan, mut k)) = parse_type(m, j, e) else { return };
            let mut ty = self.verbatim(tspan).trim().to_owned();
            k = skip_ws(m, k, e);
            if k + 2 < e && m[k] == '.' && m[k + 1] == '.' && m[k + 2] == '.' {
                ty.push_str("...");
                k = skip_ws(m, k + 3, e);
            }
            if let Some((name, _)) = read_ident_checked(m, k) {
                out.push(Param { name, ty });
            }
        };
        while i < b {
            match m[i] {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => depth = depth.saturating_sub(1),
                '<' => angle += 1,
                '>' => angle = angle.saturating_sub(1),
                ',' if depth == 0 && angle == 0 => {
                    flush(start, i, &mut out);
                    start = i + 1;
                }
                _ => {}
            }
            i += 1;
        }
        flush(start, b, &mut out);
        out
    }
}

// -- char helpers ----------------------------------------------------------

fn ident_start(c: char) -> bool {
    c.is_alphabetic() || c == '_' || c == '$'
}

fn ident_part(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

fn read_ident(m: &[char], i: usize) -> (String, usize) {
    let mut j = i;
    while j < m.len() && ident_part(m[j]) {
        j += 1;
    }
    (m[i..j].iter().collect(), j)
}

fn read_ident_checked(m: &[char], i: usize) -> Option<(String, usize)> {
    if i < m.len() && ident_start(m[i]) {
        let (w, j) = read_ident(m, i);
        // A keyword is still an identifier-shaped token; callers decide.
        Some((w, j))
    } else {
        None
    }
}

fn skip_ws(m: &[char], mut i: usize, end: usize) -> usize {
    while i < end && m[i].is_whitespace() {
        i += 1;
    }
    i
}

/// The last non-whitespace char before `i`, not before `lower`.
fn prev_significant(m: &[char], i: usize, lower: usize) -> Option<char> {
    let mut j = i;
    while j > lower {
        j -= 1;
        if !m[j].is_whitespace() {
            return Some(m[j]);
        }
    }
    None
}

fn match_pair(m: &[char], open: usize, o: char, c: char, end: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut i = open;
    while i < end {
        if m[i] == o {
            depth += 1;
        } else if m[i] == c {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

fn match_angle(m: &[char], open: usize, end: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut i = open;
    while i < end {
        match m[i] {
            '<' => depth += 1,
            '>' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// A type: qualified name, optional generics, optional array brackets.
/// Returns the char span and the index after it.
fn parse_type(m: &[char], i: usize, end: usize) -> Option<((usize, usize), usize)> {
    let (_, mut j) = read_ident_checked(m, i)?;
    loop {
        let k = skip_ws(m, j, end);
        if k < end && m[k] == '.' {
            if let Some((_, j2)) = read_ident_checked(m, skip_ws(m, k + 1, end)) {
                j = j2;
                continue;
            }
        }
        break;
    }
    let k = skip_ws(m, j, end);
    if k < end && m[k] == '<' {
        if let Some(close) = match_angle(m, k, end) {
            j = close + 1;
        }
    }
    loop {
        let k = skip_ws(m, j, end);
        if k < end && m[k] == '[' {
            if let Some(close) = match_pair(m, k, '[', ']', end) {
                j = close + 1;
                continue;
            }
        }
        break;
    }
    Some(((i, j), j))
}

#[derive(Default)]
struct Mods {
    is_static: bool,
    is_final: bool,
}

fn skip_modifiers(m: &[char], mut i: usize, end: usize) -> (Mods, usize) {
    let mut mods = Mods::default();
    loop {
        i = skip_ws(m, i, end);
        if i >= end {
            break;
        }
        if m[i] == '@' {
            let mut j = skip_ws(m, i + 1, end);
            let Some((_, mut k)) = read_ident_checked(m, j) else { break };
            loop {
                let k2 = skip_ws(m, k, end);
                if k2 < end && m[k2] == '.' {
                    if let Some((_, k3)) = read_ident_checked(m, skip_ws(m, k2 + 1, end)) {
                        k = k3;
                        continue;
                    }
                }
                break;
            }
            j = skip_ws(m, k, end);
            if j < end && m[j] == '(' {
                if let Some(close) = match_pair(m, j, '(', ')', end) {
                    j = close + 1;
                }
            }
            i = j;
            continue;
        }
        let Some((w, j)) = read_ident_checked(m, i) else { break };
        match w.as_str() {
            "public" | "private" | "protected" | "abstract" | "transient" | "volatile" | "strictfp"
            | "synchronized" | "native" | "default" => i = j,
            "static" => {
                mods.is_static = true;
                i = j;
            }
            "final" => {
                mods.is_final = true;
                i = j;
            }
            _ => break,
        }
    }
    (mods, i)
}

/// Skip an initializer up to the next `,` at depth 0 (or `end`).
fn skip_initializer(m: &[char], mut i: usize, end: usize) -> usize {
    let mut depth = 0usize;
    while i < end {
        match m[i] {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => return i,
            _ => {}
        }
        i += 1;
    }
    end
}

fn skip_enum_constants(m: &[char], mut i: usize, end: usize) -> usize {
    let mut depth = 0usize;
    while i < end {
        match m[i] {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ';' if depth == 0 => return i + 1,
            _ => {}
        }
        i += 1;
    }
    end
}

/// Replace comments and literals with spaces, keeping newlines and length.
fn mask(text: &str) -> Vec<char> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = chars.clone();
    let n = chars.len();
    let mut i = 0;
    while i < n {
        let c = chars[i];
        let start = i;
        match c {
            '/' if i + 1 < n && chars[i + 1] == '/' => {
                while i < n && chars[i] != '\n' {
                    i += 1;
                }
            }
            '/' if i + 1 < n && chars[i + 1] == '*' => {
                i += 2;
                while i + 1 < n && !(chars[i] == '*' && chars[i + 1] == '/') {
                    i += 1;
                }
                i = (i + 2).min(n);
            }
            '"' if i + 2 < n && chars[i + 1] == '"' && chars[i + 2] == '"' => {
                i += 3;
                while i < n {
                    if chars[i] == '\\' {
                        i += 2;
                        continue;
                    }
                    if chars[i] == '"' && i + 2 < n && chars[i + 1] == '"' && chars[i + 2] == '"' {
                        i += 3;
                        break;
                    }
                    i += 1;
                }
                i = i.min(n);
            }
            '"' | '\'' => {
                let quote = c;
                i += 1;
                while i < n {
                    let d = chars[i];
                    if d == '\\' {
                        i += 2;
                        continue;
                    }
                    if d == quote {
                        i += 1;
                        break;
                    }
                    if d == '\n' {
                        break; // unterminated literal
                    }
                    i += 1;
                }
                i = i.min(n);
            }
            _ => {
                i += 1;
                continue;
            }
        }
        for k in start..i.min(n) {
            if out[k] != '\n' && out[k] != '\r' {
                out[k] = ' ';
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_comments_and_literals() {
        let m = mask("int a; // class Fake {\nString s = \"}{\"; char c = '{'; /* } */ int b;");
        let s: String = m.iter().collect();
        assert!(!s.contains("Fake"));
        assert!(s.contains("int a;"));
        assert!(s.contains("int b;"));
        assert_eq!(s.matches('\n').count(), 1);
        let t = mask("String s = \"\"\"\n  class Fake { }\n  \"\"\"; int x;");
        let ts: String = t.iter().collect();
        assert!(!ts.contains("Fake"));
        assert!(ts.contains("int x;"));
    }

    #[test]
    fn finds_fields_generics_arrays_and_multiple_declarators() {
        let src = Source::parse(
            "package com.acme;\nimport java.util.List;\npublic class User {\n    private String name;\n    protected int age = 18;\n    public Map<String, List<Integer>> tags;\n    private int a, b[] = {1, 2}, c;\n    static final String CONST = \"x;y\";\n    private transient boolean flag;\n}\n",
        );
        assert_eq!(src.package.as_deref(), Some("package com.acme;"));
        assert_eq!(src.imports, ["import java.util.List;"]);
        let c = &src.classes[0];
        assert_eq!(c.name, "User");
        let names: Vec<&str> = c.fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["name", "age", "tags", "a", "b", "c", "flag"]);
        assert_eq!(c.fields[2].ty, "Map<String, List<Integer>>");
        assert_eq!(c.fields[4].ty, "int[]");
        assert!(c.fields.iter().all(|f| !f.is_static));
        assert_eq!(c.fields[1].ty, "int");
    }

    #[test]
    fn initializers_with_braces_and_anonymous_classes() {
        let src = Source::parse(
            "class X {\n    private Runnable r = new Runnable() { public void run() { int q = 1; } };\n    private int after = 2;\n    private java.util.function.Supplier<String> s = () -> { return \"a;b\"; };\n    private int last;\n}\n",
        );
        let c = &src.classes[0];
        let names: Vec<&str> = c.fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["r", "after", "s", "last"]);
    }

    #[test]
    fn constructors_setters_and_methods() {
        let src = Source::parse(
            "class User {\n    private String name;\n    private int age;\n    public User() {}\n    public User(String name, int age) { this.name = name; this.age = age; }\n    public void setName(String name) { this.name = name; }\n    public void setAge(int age) { this.age = age; }\n    public String greet(String greeting, int times) { return greeting; }\n    public static void staticHelper() {}\n}\n",
        );
        let c = &src.classes[0];
        assert_eq!(c.constructors.len(), 2);
        assert!(c.constructors[0].is_empty());
        assert_eq!(c.constructors[1].len(), 2);
        assert_eq!(c.constructors[1][0].ty, "String");
        assert_eq!(c.constructors[1][1].name, "age");
        assert_eq!(c.setter_for("name"), Some("setName"));
        assert_eq!(c.setter_for("age"), Some("setAge"));
        assert_eq!(c.setter_for("missing"), None);
        assert!(c.methods.iter().any(|m| m.name == "greet" && m.params.len() == 2));
    }

    #[test]
    fn nested_class_at_cursor() {
        let text = "class Outer {\n    private int a;\n    static class Inner {\n        private String b;\n    }\n}\n";
        let src = Source::parse(text);
        assert_eq!(src.classes.len(), 2);
        let at = text.find("String b").unwrap();
        let c = src.class_at(at).unwrap();
        assert_eq!(c.name, "Inner");
        assert_eq!(c.fields.len(), 1);
        let outer = src.class_at(text.find("int a").unwrap()).unwrap();
        assert_eq!(outer.name, "Outer");
        assert_eq!(outer.inner_classes, ["Inner"]);
        assert!(src.classes.iter().find(|c| c.name == "Inner").unwrap().is_nested);
        // Outside every class: the first one.
        assert_eq!(src.class_at(0).unwrap().name, "Outer");
    }

    #[test]
    fn records_and_generics() {
        let src = Source::parse(
            "public record Pair<A, B>(A first, B second) implements java.io.Serializable {\n    public Pair {\n        if (first == null) throw new IllegalArgumentException();\n    }\n    static int count;\n}\n",
        );
        let c = &src.classes[0];
        assert_eq!(c.kind, Kind::Record);
        assert_eq!(c.name, "Pair");
        assert_eq!(c.type_params, "<A, B>");
        assert_eq!(c.components.len(), 2);
        assert_eq!(c.components[0].ty, "A");
        assert!(c.components[0].is_final);
        assert!(c.builder_fields().iter().all(|f| f.name != "count"));
    }

    #[test]
    fn annotations_and_modifiers() {
        let src = Source::parse(
            "@SuppressWarnings({\"a\", \"b\"})\npublic class Annotated {\n    @Deprecated\n    private final String old = \"x\";\n    @javax.annotation.Nonnull private int n;\n    public <T> T generic(T t) { return t; }\n}\n",
        );
        let c = src.classes.iter().find(|c| c.name == "Annotated").unwrap();
        let names: Vec<&str> = c.fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["old", "n"]);
        assert!(c.fields[0].is_final);
        assert!(c.methods.iter().any(|m| m.name == "generic"));
    }

    #[test]
    fn enum_members_after_constants() {
        let src = Source::parse(
            "enum Color {\n    RED(1), GREEN(2) { void extra() {} };\n    private final int code;\n    Color(int code) { this.code = code; }\n    public int getCode() { return code; }\n}\n",
        );
        let c = &src.classes[0];
        assert_eq!(c.kind, Kind::Enum);
        assert_eq!(c.fields.len(), 1);
        assert_eq!(c.fields[0].name, "code");
        assert_eq!(c.constructors.len(), 1);
    }

    #[test]
    fn class_keyword_in_strings_and_qualified() {
        let src = Source::parse("class Real { Class<?> k = String.class; String s = \"class Fake {}\"; }\n");
        assert_eq!(src.classes.len(), 1);
        assert_eq!(src.classes[0].name, "Real");
    }

    #[test]
    fn decapitalize_beans_rule() {
        assert_eq!(decapitalize("Name"), "name");
        assert_eq!(decapitalize("URL"), "URL");
        assert_eq!(decapitalize("uRL"), "uRL");
        assert_eq!(capitalize("name"), "Name");
        assert_eq!(normalize_type("Map<String, Integer>"), "Map<String,Integer>");
    }

    #[test]
    fn type_param_args_strips_bounds() {
        assert_eq!(type_param_args(""), "");
        assert_eq!(type_param_args("<T>"), "<T>");
        assert_eq!(type_param_args("<T extends Number>"), "<T>");
        assert_eq!(type_param_args("<A extends Comparable<A>, B>"), "<A, B>");
        assert_eq!(type_param_args("<T extends java.util.Map<String, List<Integer>> & Serializable>"), "<T>");
        assert_eq!(type_param_args("<@Anno T, U extends X>"), "<T, U>");
    }

    #[test]
    fn unicode_text_keeps_positions() {
        let text = "// 注释 class Fake\nclass 用户 {\n    private String 名字;\n}\n";
        let src = Source::parse(text);
        // Non-ASCII identifiers are legal in Java.
        let c = &src.classes[0];
        assert_eq!(c.name, "用户");
        assert_eq!(c.fields[0].name, "名字");
        let at = text.find("名字").unwrap();
        assert_eq!(src.class_at(at).unwrap().name, "用户");
    }
}