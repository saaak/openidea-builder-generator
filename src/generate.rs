//! Builder code generation: pure functions over a parsed [`Source`], so they
//! are unit-testable without the IDE. Two shapes:
//!
//! - an inner `public static final class Builder` inserted before the class's
//!   closing brace (one undoable editor edit), with an optional static factory;
//! - a standalone `<Class>Builder` top-level class written to a new file.
//!
//! `build()` uses, in order of preference: the record's canonical constructor,
//! a no-args constructor plus setters/direct field assignment, or an all-args
//! constructor whose parameter types match the fields.

use crate::java::{ClassInfo, Field, Kind, Source, capitalize, decapitalize, normalize_type, type_param_args};

#[derive(Clone, Debug)]
pub struct Options {
    /// `custom` (the knobs below), `intellij`, `fluent` or `template`.
    pub style: String,
    pub builder_class_name: String,
    pub method_prefix: String,
    pub generate_factory: bool,
    /// Factory name; `{{Class}}`/`{{class}}` expand to the class name.
    pub factory_name: String,
    /// Where the static factory goes: `class`, `builder` or `none`.
    pub factory_location: String,
    pub build_name: String,
    /// Local variable in build(); empty picks one from the class name.
    pub build_var_name: String,
    pub private_constructor: bool,
    pub use_setters: bool,
    /// The full builder template when `style` is `template`.
    pub template: String,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            style: "custom".into(),
            builder_class_name: "Builder".into(),
            method_prefix: String::new(),
            generate_factory: true,
            factory_name: "builder".into(),
            factory_location: "class".into(),
            build_name: "build".into(),
            build_var_name: String::new(),
            private_constructor: true,
            use_setters: true,
            template: String::new(),
        }
    }
}

impl Options {
    /// The concrete knobs for a class: the `intellij` and `fluent` presets
    /// fill in factory placement and name, method prefix and build variable;
    /// `custom`/`template` keep the user's own values. Shared options (builder
    /// class name, build method name, private constructor, setters, factory
    /// generation) always apply.
    pub fn resolved(&self, class_name: &str) -> Options {
        let mut o = self.clone();
        match self.style.as_str() {
            "intellij" => {
                // The classic IntelliJ Builder plugin: a factory inside the
                // builder (`aUser()` / `anOrder()`), `setXxx` methods, `data`.
                // `U` reads as "yoo" in code names (User, Util, UUID): `a`.
                let article = if class_name.chars().next().is_some_and(|c| "AEIOaeio".contains(c)) { "an" } else { "a" };
                o.factory_location = "builder".into();
                o.factory_name = format!("{article}{{{{Class}}}}");
                o.method_prefix = "set".into();
                if o.build_var_name.is_empty() {
                    o.build_var_name = "data".into();
                }
            }
            "fluent" => {
                o.factory_location = "class".into();
                o.factory_name = "builder".into();
                o.method_prefix = "with".into();
            }
            _ => {} // custom / template: the knobs as configured
        }
        o
    }
}

/// Expands `{{Class}}` (verbatim) and `{{class}}` (decapitalized) in a name.
pub fn expand_pattern(pattern: &str, class_name: &str) -> String {
    pattern.replace("{{Class}}", class_name).replace("{{class}}", &decapitalize(class_name))
}

/// The inner builder: where to insert (byte offset) and what.
#[derive(Debug)]
pub struct Inner {
    pub insert_at: usize,
    /// The full insertion text, including separation and closing indent.
    pub text: String,
    /// Just the generated members (for the clipboard).
    pub code: String,
    /// An existing builder of the same name: replace this byte range instead
    /// of inserting (the caller asks the user first).
    pub replace: Option<Replace>,
}

/// The byte range of an existing builder declaration and its replacement.
#[derive(Debug)]
pub struct Replace {
    pub start: usize,
    pub end: usize,
    pub text: String,
}

/// The standalone builder: a new file next to the class.
#[derive(Debug)]
pub struct Standalone {
    pub file_name: String,
    pub text: String,
}

pub fn validate(opts: &Options) -> Result<(), String> {
    for (label, name) in
        [("builder class name", &opts.builder_class_name), ("build method name", &opts.build_name)]
    {
        if !is_identifier(name) {
            return Err(format!("'{name}' is not a valid Java identifier ({label})"));
        }
    }
    if !matches!(opts.style.as_str(), "custom" | "intellij" | "fluent" | "template") {
        return Err(format!("unknown builder style '{}'", opts.style));
    }
    if !matches!(opts.factory_location.as_str(), "class" | "builder" | "none") {
        return Err(format!("unknown factory location '{}'", opts.factory_location));
    }
    if !matches!(opts.method_prefix.as_str(), "" | "with" | "set") {
        return Err(format!("unknown method prefix '{}'", opts.method_prefix));
    }
    if !opts.build_var_name.is_empty() && !is_identifier(&opts.build_var_name) {
        return Err(format!("'{}' is not a valid Java identifier (build variable name)", opts.build_var_name));
    }
    if opts.style == "template" && opts.template.trim().is_empty() {
        return Err("the builder template is empty; write one in Settings › Plugins › Builder Generator".into());
    }
    // The factory name may carry {{Class}}/{{class}} tokens; check the shape.
    let probe = expand_pattern(&opts.factory_name, "Probe");
    if opts.generate_factory && opts.factory_location != "none" && !is_identifier(&probe) {
        return Err(format!("'{}' is not a valid Java identifier (factory method name)", opts.factory_name));
    }
    Ok(())
}

fn is_identifier(s: &str) -> bool {
    let mut c = s.chars();
    match c.next() {
        Some(f) if f.is_alphabetic() || f == '_' || f == '$' => {}
        _ => return false,
    }
    if !c.all(|c| c.is_alphanumeric() || c == '_' || c == '$') {
        return false;
    }
    !is_keyword(s)
}

fn is_keyword(s: &str) -> bool {
    matches!(
        s,
        "abstract" | "assert" | "boolean" | "break" | "byte" | "case" | "catch" | "char" | "class" | "const"
            | "continue" | "default" | "do" | "double" | "else" | "enum" | "extends" | "final" | "finally"
            | "float" | "for" | "goto" | "if" | "implements" | "import" | "instanceof" | "int" | "interface"
            | "long" | "native" | "new" | "package" | "private" | "protected" | "public" | "return" | "short"
            | "static" | "strictfp" | "super" | "switch" | "synchronized" | "this" | "throw" | "throws"
            | "transient" | "try" | "void" | "volatile" | "while" | "true" | "false" | "null" | "var"
            | "record" | "yield" | "sealed" | "permits"
    )
}

/// How `build()` creates the instance.
enum Plan {
    /// `return new Outer(args…);`
    Args(Vec<String>),
    /// `Outer var = new Outer();` then these statements, then `return var;`.
    Assign { var: String, lines: Vec<String> },
}

fn plan(class: &ClassInfo, opts: &Options, standalone: bool) -> Result<Plan, String> {
    let fields = class.builder_fields();
    if class.kind == Kind::Record {
        return Ok(Plan::Args(fields.iter().map(|f| f.name.clone()).collect()));
    }
    let no_args = class.constructors.is_empty() || class.constructors.iter().any(Vec::is_empty);
    // An all-args constructor must map to the fields by NAME and type, and
    // the arguments are emitted in the constructor's parameter order — a
    // positional type match alone would silently swap same-typed fields.
    let all_args: Option<Vec<String>> = class.constructors.iter().find_map(|params| {
        if params.len() != fields.len() {
            return None;
        }
        let mut args = Vec::with_capacity(params.len());
        for p in params {
            let f = fields.iter().find(|f| f.name == p.name && normalize_type(&f.ty) == normalize_type(&p.ty))?;
            if args.contains(&f.name) {
                return None; // ambiguous mapping
            }
            args.push(f.name.clone());
        }
        Some(args)
    });
    let var = variable_name(class, fields, opts)?;
    if no_args {
        let mut lines = Vec::new();
        let mut missing = Vec::new();
        for f in fields {
            let setter = if opts.use_setters { class.setter_for(&f.name) } else { None };
            if let Some(setter) = setter {
                lines.push(format!("{var}.{setter}({});", f.name));
            } else if standalone || f.is_final {
                missing.push(f.name.as_str());
            } else {
                lines.push(format!("{var}.{} = {};", f.name, f.name));
            }
        }
        if missing.is_empty() {
            return Ok(Plan::Assign { var, lines });
        }
        if let Some(args) = all_args {
            return Ok(Plan::Args(args));
        }
        let list = missing.join(", ");
        return Err(if standalone {
            format!(
                "a standalone builder needs a setter for every field or an all-args constructor; no setter for: {list}. Use the inner builder instead."
            )
        } else {
            format!(
                "final fields without setters need an all-args constructor; no setter for: {list}. Add a constructor or setters first."
            )
        });
    }
    if let Some(args) = all_args {
        return Ok(Plan::Args(args));
    }
    Err(format!(
        "class '{}' has neither a no-args constructor nor an all-args constructor whose parameters match the fields by name and type; add one first.",
        class.name
    ))
}

/// The local variable in `build()`: the configured name, else one derived
/// from the class name, never shadowing a field.
fn variable_name(class: &ClassInfo, fields: &[Field], opts: &Options) -> Result<String, String> {
    if !opts.build_var_name.is_empty() {
        let v = opts.build_var_name.clone();
        if !fields.iter().any(|f| f.name == v) {
            return Ok(v);
        }
        if opts.style != "intellij" {
            return Err(format!("the build variable '{v}' shadows a field; pick another name in settings."));
        }
        // The intellij preset's `data` degrades to the automatic name.
    }
    let mut var = decapitalize(&class.name);
    if is_keyword(&var) || fields.iter().any(|f| f.name == var) {
        var = "instance".into();
    }
    if fields.iter().any(|f| f.name == var) {
        var = "result".into();
    }
    Ok(var)
}

/// Fluent method name for a field under the configured prefix.
fn fluent_name(field: &str, prefix: &str) -> String {
    if prefix.is_empty() { field.to_owned() } else { format!("{prefix}{}", capitalize(field)) }
}

/// Fluent method names, checked against the build method and a factory that
/// lives inside the builder class (`factory_inside`).
fn check_method_names(class: &ClassInfo, opts: &Options, factory_inside: Option<&str>) -> Result<Vec<(String, String, String)>, String> {
    let fields = class.builder_fields();
    let mut out = Vec::new();
    for f in fields {
        let m = fluent_name(&f.name, &opts.method_prefix);
        if m == opts.build_name {
            return Err(format!(
                "field '{}' would produce a method '{m}' that collides with the build method; change the build method name or the prefix in settings.",
                f.name
            ));
        }
        if let Some(fname) = factory_inside {
            if m == fname {
                return Err(format!(
                    "field '{}' would produce a method '{m}' that collides with the factory method; change the factory method name or the prefix in settings.",
                    f.name
                ));
            }
        }
        if out.iter().any(|(prev, _, _): &(String, String, String)| prev == &m) {
            return Err(format!("two fields produce the same builder method '{m}'; use a method prefix in settings."));
        }
        out.push((m, f.ty.clone(), f.name.clone()));
    }
    Ok(out)
}

/// The inner static builder, inserted before the class's closing brace.
pub fn inner(src: &Source, class: &ClassInfo, opts: &Options) -> Result<Inner, String> {
    validate(opts)?;
    if !matches!(class.kind, Kind::Class | Kind::Record) {
        return Err(format!("'{}' is not a class or record; builders are generated for classes and records.", class.name));
    }
    let fields = class.builder_fields();
    if fields.is_empty() {
        return Err(format!("class '{}' has no instance fields to build.", class.name));
    }
    let existing = src.inner_class(class, &opts.builder_class_name);
    let opts = &opts.resolved(&class.name);
    let factory_name = expand_pattern(&opts.factory_name, &class.name);
    let factory_on_class =
        opts.generate_factory && opts.factory_location == "class" && !class.methods.iter().any(|m| m.name == factory_name);
    let factory_in_builder = opts.generate_factory && opts.factory_location == "builder";
    let methods = check_method_names(class, opts, factory_in_builder.then_some(factory_name.as_str()))?;
    let plan = plan(class, opts, false)?;
    // Declarations keep bounds (`<T extends Number>`); type references use
    // the parameter names only (`<T>`).
    let tp_decl = &class.type_params;
    let tp_args = type_param_args(tp_decl);
    let builder_ref = format!("{}{tp_args}", opts.builder_class_name);
    let outer_ref = format!("{}{tp_args}", class.name);
    let diamond = if tp_decl.is_empty() { "" } else { "<>" };

    let class_indent = line_indent(&src.text, src.byte_of(class.decl_start)).to_owned();
    let unit = indent_unit(src, class, &class_indent);
    let i1 = format!("{class_indent}{unit}");
    let i2 = format!("{i1}{unit}");
    let i3 = format!("{i2}{unit}");

    let code = if opts.style == "template" {
        let vars = template_vars(class, opts, &factory_name, &plan, &methods, &unit, &opts.builder_class_name);
        let rendered = crate::template::render(&opts.template, &vars)?;
        // The template is written at column 0; shift it to the member indent.
        rendered
            .lines()
            .map(|l| if l.trim().is_empty() { String::new() } else { format!("{i1}{l}") })
            .collect::<Vec<_>>()
            .join("\n")
            + "\n"
    } else {
        let mut lines: Vec<String> = Vec::new();
        if factory_on_class {
            for l in factory_lines(&opts.builder_class_name, &builder_ref, tp_decl, diamond, &factory_name, &unit) {
                lines.push(format!("{i1}{l}"));
            }
            lines.push(String::new());
        }
        lines.push(format!("{i1}public static final class {}{tp_decl} {{", opts.builder_class_name));
        for f in fields {
            lines.push(format!("{i2}private {} {};", f.ty, f.name));
        }
        lines.push(String::new());
        if opts.private_constructor {
            lines.push(format!("{i2}private {}() {{", opts.builder_class_name));
            lines.push(format!("{i2}}}"));
            lines.push(String::new());
        }
        if factory_in_builder {
            for l in factory_lines(&opts.builder_class_name, &builder_ref, tp_decl, diamond, &factory_name, &unit) {
                lines.push(format!("{i2}{l}"));
            }
            lines.push(String::new());
        }
        for (i, (m, ty, name)) in methods.iter().enumerate() {
            if i > 0 {
                lines.push(String::new());
            }
            lines.push(format!("{i2}public {builder_ref} {m}({ty} {name}) {{"));
            lines.push(format!("{i3}this.{name} = {name};"));
            lines.push(format!("{i3}return this;"));
            lines.push(format!("{i2}}}"));
        }
        lines.push(String::new());
        lines.push(format!("{i2}public {outer_ref} {}() {{", opts.build_name));
        render_build(&mut lines, &plan, &outer_ref, &class.name, diamond, &i3);
        lines.push(format!("{i2}}}"));
        lines.push(format!("{i1}}}"));
        lines.join("\n") + "\n"
    };

    // Insert on the closing brace's own line when it has only whitespace
    // before it; otherwise right before the brace (a one-line class body).
    let closing = src.byte_of(class.body.1);
    let line_start = src.text[..closing].rfind('\n').map_or(0, |i| i + 1);
    let body_empty = src.verbatim((class.body.0 + 1, class.body.1)).trim().is_empty();
    let (insert_at, text) = if src.text[line_start..closing].chars().all(char::is_whitespace) {
        (line_start, if body_empty { code.clone() } else { format!("\n{code}") })
    } else {
        (closing, format!("\n{code}{class_indent}"))
    };
    // With a builder of the same name already there, offer its exact range
    // for replacement: from the first non-whitespace char of its declaration
    // line through its closing brace. The surrounding indent and newline stay.
    let replace = existing.map(|old| {
        let decl = src.byte_of(old.decl_start);
        let line = src.text[..decl].rfind('\n').map_or(0, |i| i + 1);
        let start = src.text[line..decl].find(|c: char| !c.is_whitespace()).map_or(decl, |i| line + i);
        let end = src.byte_of(old.body.1) + 1;
        let t = code.strip_prefix(i1.as_str()).unwrap_or(&code);
        let t = t.strip_suffix('\n').unwrap_or(t);
        Replace { start, end, text: t.to_owned() }
    });
    Ok(Inner { insert_at, text, code, replace })
}

/// The static factory method, relative indentation (first line at column 0).
fn factory_lines(
    builder_name: &str,
    builder_ref: &str,
    tp: &str,
    diamond: &str,
    factory_name: &str,
    unit: &str,
) -> Vec<String> {
    let tp_space = if tp.is_empty() { String::new() } else { format!("{tp} ") };
    vec![
        format!("public static {tp_space}{builder_ref} {factory_name}() {{"),
        format!("{unit}return new {builder_name}{diamond}();"),
        "}".to_owned(),
    ]
}

/// The values a user template sees.
fn template_vars(
    class: &ClassInfo,
    opts: &Options,
    factory_name: &str,
    plan: &Plan,
    methods: &[(String, String, String)],
    unit: &str,
    builder_name: &str,
) -> crate::template::Vars {
    let tp_decl = &class.type_params;
    let tp_args = type_param_args(tp_decl);
    let diamond = if tp_decl.is_empty() { "" } else { "<>" };
    let outer_ref = format!("{}{tp_args}", class.name);
    let builder_ref = format!("{builder_name}{tp_args}");
    let var = match plan {
        Plan::Assign { var, .. } => var.clone(),
        Plan::Args(_) => variable_name(class, class.builder_fields(), opts).unwrap_or_else(|_| "instance".into()),
    };
    let fields = class
        .builder_fields()
        .iter()
        .map(|f| crate::template::FieldVars {
            name: f.name.clone(),
            capitalized: capitalize(&f.name),
            ty: f.ty.clone(),
            method: methods.iter().find(|(_, _, n)| n == &f.name).map(|(m, _, _)| m.clone()).unwrap_or_default(),
            setter: class.setter_for(&f.name).unwrap_or_default().to_owned(),
        })
        .collect();
    let factory = if opts.generate_factory && opts.factory_location != "none" {
        factory_lines(builder_name, &builder_ref, tp_decl, diamond, factory_name, unit)
    } else {
        Vec::new()
    };
    crate::template::Vars {
        class: class.name.clone(),
        class_decap: decapitalize(&class.name),
        builder: builder_name.to_owned(),
        var,
        type_params: tp_decl.clone(),
        type_args: tp_args.clone(),
        diamond: diamond.to_owned(),
        factory_name: factory_name.to_owned(),
        build_name: opts.build_name.clone(),
        fields,
        build_body: build_body_lines(plan, &outer_ref, &class.name, diamond),
        factory,
    }
}

/// The standalone `<Class>Builder` file, in the same package.
pub fn standalone(src: &Source, class: &ClassInfo, opts: &Options) -> Result<Standalone, String> {
    validate(opts)?;
    if !matches!(class.kind, Kind::Class | Kind::Record) {
        return Err(format!("'{}' is not a class or record; builders are generated for classes and records.", class.name));
    }
    if class.is_nested {
        return Err(format!("'{}' is a nested class; a standalone builder cannot access it. Use the inner builder.", class.name));
    }
    let fields = class.builder_fields();
    if fields.is_empty() {
        return Err(format!("class '{}' has no instance fields to build.", class.name));
    }
    let opts = &opts.resolved(&class.name);
    let builder_name = format!("{}{}", class.name, opts.builder_class_name);
    let factory_name = expand_pattern(&opts.factory_name, &class.name);
    let methods = check_method_names(class, opts, Some(&factory_name))?;
    let plan = plan(class, opts, true)?;
    let tp_decl = &class.type_params;
    let tp_args = type_param_args(tp_decl);
    let builder_ref = format!("{builder_name}{tp_args}");
    let outer_ref = format!("{}{tp_args}", class.name);
    let diamond = if tp_decl.is_empty() { "" } else { "<>" };
    let unit = global_indent_unit(&src.text);
    let i1 = unit.clone();
    let i2 = format!("{unit}{unit}");

    let mut lines: Vec<String> = Vec::new();
    if let Some(pkg) = &src.package {
        lines.push(pkg.clone());
        lines.push(String::new());
    }
    if !src.imports.is_empty() {
        for imp in &src.imports {
            lines.push(imp.clone());
        }
        lines.push(String::new());
    }
    if opts.style == "template" {
        let vars = template_vars(class, opts, &factory_name, &plan, &methods, &unit, &builder_name);
        let rendered = crate::template::render(&opts.template, &vars)?;
        lines.extend(rendered.lines().map(str::to_owned));
    } else {
        lines.push(format!("public final class {builder_name}{tp_decl} {{"));
        for f in fields {
            lines.push(format!("{i1}private {} {};", f.ty, f.name));
        }
        lines.push(String::new());
        if opts.private_constructor {
            lines.push(format!("{i1}private {builder_name}() {{"));
            lines.push(format!("{i1}}}"));
            lines.push(String::new());
        }
        // The factory is the standalone builder's entry point: always there.
        for l in factory_lines(&builder_name, &builder_ref, tp_decl, diamond, &factory_name, &unit) {
            lines.push(format!("{i1}{l}"));
        }
        for (m, ty, name) in &methods {
            lines.push(String::new());
            lines.push(format!("{i1}public {builder_ref} {m}({ty} {name}) {{"));
            lines.push(format!("{i2}this.{name} = {name};"));
            lines.push(format!("{i2}return this;"));
            lines.push(format!("{i1}}}"));
        }
        lines.push(String::new());
        lines.push(format!("{i1}public {outer_ref} {}() {{", opts.build_name));
        render_build(&mut lines, &plan, &outer_ref, &class.name, diamond, &i2);
        lines.push(format!("{i1}}}"));
        lines.push("}".to_owned());
    }
    Ok(Standalone { file_name: format!("{builder_name}.java"), text: lines.join("\n") + "\n" })
}

/// `build()` statements without indentation (for templates and splicing).
fn build_body_lines(plan: &Plan, outer_ref: &str, outer_name: &str, diamond: &str) -> Vec<String> {
    match plan {
        Plan::Args(args) => vec![format!("return new {outer_name}{diamond}({});", args.join(", "))],
        Plan::Assign { var, lines: stmts } => {
            let mut out = vec![format!("{outer_ref} {var} = new {outer_name}{diamond}();")];
            out.extend(stmts.iter().cloned());
            out.push(format!("return {var};"));
            out
        }
    }
}

fn render_build(lines: &mut Vec<String>, plan: &Plan, outer_ref: &str, outer_name: &str, diamond: &str, indent: &str) {
    for l in build_body_lines(plan, outer_ref, outer_name, diamond) {
        lines.push(format!("{indent}{l}"));
    }
}

/// Leading whitespace of the line containing `byte`.
fn line_indent(text: &str, byte: usize) -> &str {
    let start = text[..byte].rfind('\n').map_or(0, |i| i + 1);
    let line = &text[start..];
    let end = line.find(|c: char| !c.is_whitespace()).unwrap_or(line.len());
    &line[..end]
}

/// One indent step inside the class: from its first indented member line,
/// else the file's tab/space style, else four spaces.
fn indent_unit(src: &Source, class: &ClassInfo, class_indent: &str) -> String {
    let body = (src.byte_of(class.body.0), src.byte_of(class.body.1));
    for line in src.text[body.0..body.1].lines() {
        let trimmed = line.trim_start();
        if trimmed.is_empty() {
            continue;
        }
        let indent = &line[..line.len() - trimmed.len()];
        if indent.len() > class_indent.len() && indent.starts_with(class_indent) {
            return indent[class_indent.len()..].to_owned();
        }
    }
    global_indent_unit(&src.text)
}

fn global_indent_unit(text: &str) -> String {
    if text.lines().any(|l| l.starts_with('\t')) { "\t".into() } else { "    ".into() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts() -> Options {
        Options::default()
    }

    #[test]
    fn simple_pojo_inner_builder() {
        let text = "package com.acme;\n\npublic class User {\n    private String name;\n    private int age;\n}\n";
        let src = Source::parse(text);
        let built = inner(&src, &src.classes[0], &opts()).unwrap();
        let expected = "\n    public static Builder builder() {\n        return new Builder();\n    }\n\n    public static final class Builder {\n        private String name;\n        private int age;\n\n        private Builder() {\n        }\n\n        public Builder name(String name) {\n            this.name = name;\n            return this;\n        }\n\n        public Builder age(int age) {\n            this.age = age;\n            return this;\n        }\n\n        public User build() {\n            User user = new User();\n            user.name = name;\n            user.age = age;\n            return user;\n        }\n    }\n";
        assert_eq!(built.text, expected);
        assert_eq!(built.insert_at, text.rfind('}').unwrap());
        let mut result = text.to_owned();
        result.insert_str(built.insert_at, &built.text);
        assert!(result.ends_with("    }\n}\n"));
        assert!(result.contains("public static Builder builder()"));
    }

    #[test]
    fn prefix_and_names_from_options() {
        let text = "class User {\n    private String name;\n}\n";
        let src = Source::parse(text);
        let o = Options {
            method_prefix: "with".into(),
            builder_class_name: "Bldr".into(),
            factory_name: "newBuilder".into(),
            build_name: "create".into(),
            private_constructor: false,
            ..opts()
        };
        let built = inner(&src, &src.classes[0], &o).unwrap();
        assert!(built.code.contains("public static Bldr newBuilder()"));
        assert!(built.code.contains("public static final class Bldr {"));
        assert!(built.code.contains("public Bldr withName(String name)"));
        assert!(built.code.contains("public User create()"));
        assert!(!built.code.contains("private Bldr()"));
    }

    #[test]
    fn setters_win_when_present() {
        let text = "class User {\n    private String name;\n    public void setName(String name) { this.name = name; }\n}\n";
        let src = Source::parse(text);
        let built = inner(&src, &src.classes[0], &opts()).unwrap();
        assert!(built.code.contains("user.setName(name);"));
        assert!(!built.code.contains("user.name = name;"));
        let o = Options { use_setters: false, ..opts() };
        let built2 = inner(&src, &src.classes[0], &o).unwrap();
        assert!(built2.code.contains("user.name = name;"));
    }

    #[test]
    fn all_args_constructor_only() {
        let text = "class User {\n    private final String name;\n    private final int age;\n    public User(String name, int age) { this.name = name; this.age = age; }\n}\n";
        let src = Source::parse(text);
        let built = inner(&src, &src.classes[0], &opts()).unwrap();
        assert!(built.code.contains("return new User(name, age);"));
    }

    #[test]
    fn no_usable_constructor_is_an_error() {
        let text = "class User {\n    private String name;\n    public User(String name, int extra) { this.name = name; }\n}\n";
        let src = Source::parse(text);
        let err = inner(&src, &src.classes[0], &opts()).unwrap_err();
        assert!(err.contains("no-args"), "{err}");
    }

    #[test]
    fn record_uses_canonical_constructor() {
        let text = "public record Point(int x, int y) {}\n";
        let src = Source::parse(text);
        let built = inner(&src, &src.classes[0], &opts()).unwrap();
        assert!(built.code.contains("return new Point(x, y);"));
        assert!(built.code.contains("public Builder x(int x)"));
    }

    #[test]
    fn generic_class() {
        let text = "class Box<T> {\n    private T value;\n}\n";
        let src = Source::parse(text);
        let built = inner(&src, &src.classes[0], &opts()).unwrap();
        assert!(built.code.contains("public static <T> Builder<T> builder()"));
        assert!(built.code.contains("return new Builder<>();"));
        assert!(built.code.contains("public static final class Builder<T> {"));
        assert!(built.code.contains("public Builder<T> value(T value)"));
        assert!(built.code.contains("public Box<T> build()"));
        assert!(built.code.contains("Box<T> box = new Box<>();"));
    }

    #[test]
    fn bounded_generic_keeps_bounds_only_in_declarations() {
        let text = "class Box<T extends Number> {\n    private T value;\n}\n";
        let src = Source::parse(text);
        let built = inner(&src, &src.classes[0], &opts()).unwrap();
        assert!(built.code.contains("public static <T extends Number> Builder<T> builder()"));
        assert!(built.code.contains("public static final class Builder<T extends Number> {"));
        assert!(built.code.contains("public Builder<T> value(T value)"));
        assert!(built.code.contains("public Box<T> build()"));
        assert!(built.code.contains("Box<T> box = new Box<>();"));
        assert!(!built.code.contains("Box<T extends"), "bounds must not appear in type references");
        assert!(!built.code.contains("Builder<T extends Number> value"));
    }

    #[test]
    fn bounded_generic_standalone() {
        let text = "class Box<T extends Number> {\n    private T value;\n    public Box(T value) { this.value = value; }\n}\n";
        let src = Source::parse(text);
        let st = standalone(&src, &src.classes[0], &opts()).unwrap();
        assert!(st.text.contains("public final class BoxBuilder<T extends Number> {"));
        assert!(st.text.contains("public static <T extends Number> BoxBuilder<T> builder()"));
        assert!(st.text.contains("public BoxBuilder<T> value(T value)"));
        assert!(st.text.contains("public Box<T> build()"));
        assert!(st.text.contains("return new Box<>(value);"));
        assert!(!st.text.contains("Box<T extends"));
    }

    #[test]
    fn constructor_arguments_follow_parameter_names() {
        // Same-typed fields in a different order than the constructor's
        // parameters: arguments must follow the parameter-to-field mapping.
        let text = "class Person {\n    private final String first;\n    private final String last;\n    public Person(String last, String first) { this.first = first; this.last = last; }\n}\n";
        let src = Source::parse(text);
        let built = inner(&src, &src.classes[0], &opts()).unwrap();
        assert!(built.code.contains("return new Person(last, first);"));
    }

    #[test]
    fn reordered_mixed_type_constructor() {
        let text = "class User {\n    private final String name;\n    private final int age;\n    public User(int age, String name) { this.name = name; this.age = age; }\n}\n";
        let src = Source::parse(text);
        let built = inner(&src, &src.classes[0], &opts()).unwrap();
        assert!(built.code.contains("return new User(age, name);"));
    }

    #[test]
    fn unmappable_constructor_is_rejected() {
        // Types match positionally but parameter names map to no field:
        // refuse instead of silently swapping values.
        let text = "class Person {\n    private final String first;\n    private final String last;\n    public Person(String a, String b) { first = a; last = b; }\n}\n";
        let src = Source::parse(text);
        let err = inner(&src, &src.classes[0], &opts()).unwrap_err();
        assert!(err.contains("by name and type"), "{err}");
    }

    #[test]
    fn existing_builder_offers_replacement() {
        let text = "class User {\n    private String name;\n    public static Builder builder() { return null; }\n    static class Builder {}\n}\n";
        let src = Source::parse(text);
        let built = inner(&src, &src.classes[0], &opts()).unwrap();
        let rep = built.replace.expect("a replacement is offered");
        assert_eq!(&text[rep.start..rep.end], "static class Builder {}");
        let mut result = text.to_owned();
        result.replace_range(rep.start..rep.end, &rep.text);
        assert_eq!(result.matches("class Builder").count(), 1);
        assert!(result.contains("public Builder name(String name)"));
        // The existing factory method is not duplicated.
        assert_eq!(result.matches("public static Builder builder()").count(), 1);
        // Only the factory exists: no replacement, and it is not duplicated.
        let text2 = "class User {\n    private String name;\n    public static Object builder() { return null; }\n}\n";
        let src2 = Source::parse(text2);
        let built2 = inner(&src2, &src2.classes[0], &opts()).unwrap();
        assert!(built2.replace.is_none());
        assert!(!built2.code.contains("public static Builder builder()"));
    }

    #[test]
    fn build_method_collision() {
        let text = "class User {\n    private String build;\n}\n";
        let src = Source::parse(text);
        let err = inner(&src, &src.classes[0], &opts()).unwrap_err();
        assert!(err.contains("collides"), "{err}");
    }

    #[test]
    fn one_line_and_empty_bodies() {
        let text = "class User { private String name; }";
        let src = Source::parse(text);
        let built = inner(&src, &src.classes[0], &opts()).unwrap();
        let mut result = text.to_owned();
        result.insert_str(built.insert_at, &built.text);
        assert!(result.starts_with("class User { private String name; \n"));
        assert!(result.ends_with("    }\n}"));

        let text2 = "class Empty {\n}\n";
        let src2 = Source::parse(text2);
        // No fields: an error, not an empty builder.
        assert!(inner(&src2, &src2.classes[0], &opts()).is_err());
    }

    #[test]
    fn tabs_are_kept() {
        let text = "class User {\n\tprivate String name;\n}\n";
        let src = Source::parse(text);
        let built = inner(&src, &src.classes[0], &opts()).unwrap();
        assert!(built.code.contains("\tpublic static Builder builder()"));
        assert!(built.code.contains("\t\tprivate String name;"));
    }

    #[test]
    fn standalone_with_setters() {
        let text = "package com.acme;\n\nimport java.util.List;\n\npublic class User {\n    private String name;\n    private List<String> tags;\n    public void setName(String name) { this.name = name; }\n    public void setTags(List<String> tags) { this.tags = tags; }\n}\n";
        let src = Source::parse(text);
        let st = standalone(&src, &src.classes[0], &opts()).unwrap();
        assert_eq!(st.file_name, "UserBuilder.java");
        assert!(st.text.starts_with("package com.acme;\n\nimport java.util.List;\n\npublic final class UserBuilder {"));
        assert!(st.text.contains("public static UserBuilder builder()"));
        assert!(st.text.contains("user.setName(name);"));
        assert!(st.text.contains("user.setTags(tags);"));
        assert!(st.text.contains("public User build()"));
    }

    #[test]
    fn standalone_needs_setters_or_all_args() {
        let text = "class User {\n    private String name;\n}\n";
        let src = Source::parse(text);
        let err = standalone(&src, &src.classes[0], &opts()).unwrap_err();
        assert!(err.contains("standalone"), "{err}");
        let text2 = "class User {\n    private String name;\n    public User(String name) { this.name = name; }\n}\n";
        let src2 = Source::parse(text2);
        let st = standalone(&src2, &src2.classes[0], &opts()).unwrap();
        assert!(st.text.contains("return new User(name);"));
    }

    #[test]
    fn standalone_rejects_nested_classes() {
        let text = "class Outer {\n    static class Inner {\n        private String a;\n    }\n}\n";
        let src = Source::parse(text);
        let inner_cls = src.classes.iter().find(|c| c.name == "Inner").unwrap();
        let err = standalone(&src, inner_cls, &opts()).unwrap_err();
        assert!(err.contains("nested"), "{err}");
    }

    #[test]
    fn var_name_avoids_field_shadowing() {
        let text = "class User {\n    private String user;\n}\n";
        let src = Source::parse(text);
        let built = inner(&src, &src.classes[0], &opts()).unwrap();
        assert!(built.code.contains("User instance = new User();"));
        assert!(built.code.contains("instance.user = user;"));
    }

    #[test]
    fn invalid_option_names() {
        let o = Options { builder_class_name: "1Bad".into(), ..opts() };
        assert!(validate(&o).is_err());
        let o = Options { build_name: "class".into(), ..opts() };
        assert!(validate(&o).is_err());
        let o = Options { method_prefix: "put".into(), ..opts() };
        assert!(validate(&o).is_err());
        let o = Options { style: "fancy".into(), ..opts() };
        assert!(validate(&o).is_err());
        let o = Options { factory_location: "outside".into(), ..opts() };
        assert!(validate(&o).is_err());
        let o = Options { build_var_name: "2fast".into(), ..opts() };
        assert!(validate(&o).is_err());
        let o = Options { style: "template".into(), ..opts() };
        assert!(validate(&o).unwrap_err().contains("template is empty"));
    }

    const COUPON_CLASS: &str = "class PartnerUserCouponResponseData {\n    private Integer code;\n    private List<PartnerUserCouponView> coupons;\n    public void setCode(Integer code) { this.code = code; }\n    public void setCoupons(List<PartnerUserCouponView> coupons) { this.coupons = coupons; }\n}\n";

    const INTELLIJ_SHAPE: &str = "    public static final class Builder {\n        private Integer code;\n        private List<PartnerUserCouponView> coupons;\n\n        private Builder() {\n        }\n\n        public static Builder aPartnerUserCouponResponseData() {\n            return new Builder();\n        }\n\n        public Builder setCode(Integer code) {\n            this.code = code;\n            return this;\n        }\n\n        public Builder setCoupons(List<PartnerUserCouponView> coupons) {\n            this.coupons = coupons;\n            return this;\n        }\n\n        public PartnerUserCouponResponseData build() {\n            PartnerUserCouponResponseData data = new PartnerUserCouponResponseData();\n            data.setCode(code);\n            data.setCoupons(coupons);\n            return data;\n        }\n    }\n";

    #[test]
    fn intellij_preset_matches_the_classic_shape() {
        let src = Source::parse(COUPON_CLASS);
        let o = Options { style: "intellij".into(), ..opts() };
        let built = inner(&src, &src.classes[0], &o).unwrap();
        assert_eq!(built.code, INTELLIJ_SHAPE);
        assert!(!built.code.contains("public static Builder builder()"), "no factory on the class");
    }

    #[test]
    fn intellij_an_before_vowel() {
        let src = Source::parse("class Apple {\n    private int x;\n}\n");
        let o = Options { style: "intellij".into(), ..opts() };
        let built = inner(&src, &src.classes[0], &o).unwrap();
        assert!(built.code.contains("public static Builder anApple()"));
    }

    #[test]
    fn fluent_preset() {
        let src = Source::parse("class User {\n    private String name;\n}\n");
        let o = Options { style: "fluent".into(), ..opts() };
        let built = inner(&src, &src.classes[0], &o).unwrap();
        assert!(built.code.contains("public static Builder builder()"));
        assert!(built.code.contains("public Builder withName(String name)"));
    }

    #[test]
    fn custom_knobs_reproduce_intellij() {
        let src = Source::parse(COUPON_CLASS);
        let o = Options {
            factory_location: "builder".into(),
            factory_name: "a{{Class}}".into(),
            method_prefix: "set".into(),
            build_var_name: "data".into(),
            ..opts()
        };
        let built = inner(&src, &src.classes[0], &o).unwrap();
        assert_eq!(built.code, INTELLIJ_SHAPE);
    }

    #[test]
    fn factory_location_none_and_class_dedup() {
        let src = Source::parse("class User {\n    private String name;\n}\n");
        let o = Options { factory_location: "none".into(), ..opts() };
        let built = inner(&src, &src.classes[0], &o).unwrap();
        assert!(!built.code.contains("public static Builder"));
        // A factory inside the builder colliding with a fluent method.
        let src2 = Source::parse("class User {\n    private String aUser;\n}\n");
        let o2 = Options { factory_location: "builder".into(), factory_name: "a{{Class}}".into(), ..opts() };
        assert!(inner(&src2, &src2.classes[0], &o2).unwrap_err().contains("collides"));
    }

    #[test]
    fn build_var_name_rules() {
        let src = Source::parse("class User {\n    private String name;\n}\n");
        let o = Options { build_var_name: "name".into(), ..opts() };
        assert!(inner(&src, &src.classes[0], &o).unwrap_err().contains("shadows"));
        // The intellij preset's `data` degrades when a field owns the name.
        let src2 = Source::parse("class User {\n    private String data;\n}\n");
        let o2 = Options { style: "intellij".into(), ..opts() };
        let built = inner(&src2, &src2.classes[0], &o2).unwrap();
        assert!(built.code.contains("User user = new User();"));
    }

    const INTELLIJ_TEMPLATE: &str = "public static final class {{Builder}} {\n{{#fields}}\n    private {{type}} {{name}};\n{{/fields}}\n\n    private {{Builder}}() {\n    }\n\n    {{factory}}\n{{#fields}}\n\n    public {{Builder}} {{method}}({{type}} {{name}}) {\n        this.{{name}} = {{name}};\n        return this;\n    }\n{{/fields}}\n\n    public {{Class}} {{buildName}}() {\n        {{buildBody}}\n    }\n}\n";

    #[test]
    fn template_mode_reproduces_intellij() {
        let src = Source::parse(COUPON_CLASS);
        let o = Options {
            style: "template".into(),
            template: INTELLIJ_TEMPLATE.into(),
            factory_location: "builder".into(),
            factory_name: "a{{Class}}".into(),
            method_prefix: "set".into(),
            build_var_name: "data".into(),
            ..opts()
        };
        let built = inner(&src, &src.classes[0], &o).unwrap();
        assert_eq!(built.code, INTELLIJ_SHAPE);
    }

    #[test]
    fn template_errors_surface() {
        let src = Source::parse(COUPON_CLASS);
        let o = Options { style: "template".into(), template: "{{#fields}}\n{{typo}}\n{{/fields}}".into(), ..opts() };
        assert!(inner(&src, &src.classes[0], &o).unwrap_err().contains("{{typo}}"));
    }

    #[test]
    fn template_standalone_gets_the_package_header() {
        let text = "package com.acme;\n\nimport java.util.List;\n\npublic class User {\n    private String name;\n    public void setName(String name) { this.name = name; }\n}\n";
        let src = Source::parse(text);
        let o = Options {
            style: "template".into(),
            template: "public final class {{Builder}} {\n{{#fields}}\n    private {{type}} {{name}};\n{{/fields}}\n\n    {{factory}}\n{{#fields}}\n\n    public {{Builder}} {{method}}({{type}} {{name}}) {\n        this.{{name}} = {{name}};\n        return this;\n    }\n{{/fields}}\n\n    public {{Class}} {{buildName}}() {\n        {{buildBody}}\n    }\n}\n".into(),
            method_prefix: "set".into(),
            ..opts()
        };
        let st = standalone(&src, &src.classes[0], &o).unwrap();
        assert_eq!(st.file_name, "UserBuilder.java");
        assert!(st.text.starts_with("package com.acme;\n\nimport java.util.List;\n\npublic final class UserBuilder {"));
        assert!(st.text.contains("public static UserBuilder builder()"));
        assert!(st.text.contains("user.setName(name);"));
    }

    #[test]
    fn template_record_and_generics() {
        let src = Source::parse("record Pair<A, B>(A first, B second) {}\n");
        let o = Options {
            style: "template".into(),
            template: "public static final class {{Builder}}{{typeParams}} {\n{{#fields}}\n    private {{type}} {{name}};\n{{/fields}}\n\n    public {{Class}}{{typeArgs}} {{buildName}}() {\n        {{buildBody}}\n    }\n}\n".into(),
            ..opts()
        };
        let built = inner(&src, &src.classes[0], &o).unwrap();
        assert!(built.code.contains("public static final class Builder<A, B> {"));
        assert!(built.code.contains("return new Pair<>(first, second);"));
    }
}