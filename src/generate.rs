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

use crate::java::{ClassInfo, Field, Kind, Source, capitalize, decapitalize, normalize_type};

#[derive(Clone, Debug)]
pub struct Options {
    pub builder_class_name: String,
    pub method_prefix: String,
    pub generate_factory: bool,
    pub factory_name: String,
    pub build_name: String,
    pub private_constructor: bool,
    pub use_setters: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            builder_class_name: "Builder".into(),
            method_prefix: String::new(),
            generate_factory: true,
            factory_name: "builder".into(),
            build_name: "build".into(),
            private_constructor: true,
            use_setters: true,
        }
    }
}

/// The inner builder: where to insert (byte offset) and what.
#[derive(Debug)]
pub struct Inner {
    pub insert_at: usize,
    /// The full insertion text, including separation and closing indent.
    pub text: String,
    /// Just the generated members (for the clipboard).
    pub code: String,
}

/// The standalone builder: a new file next to the class.
#[derive(Debug)]
pub struct Standalone {
    pub file_name: String,
    pub text: String,
}

pub fn validate(opts: &Options) -> Result<(), String> {
    for (label, name) in
        [("builder class name", &opts.builder_class_name), ("factory method name", &opts.factory_name), ("build method name", &opts.build_name)]
    {
        if !is_identifier(name) {
            return Err(format!("'{name}' is not a valid Java identifier ({label})"));
        }
    }
    if !matches!(opts.method_prefix.as_str(), "" | "with" | "set") {
        return Err(format!("unknown method prefix '{}'", opts.method_prefix));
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
    let all_args = class.constructors.iter().find(|params| {
        params.len() == fields.len()
            && params.iter().zip(fields).all(|(p, f)| normalize_type(&p.ty) == normalize_type(&f.ty))
    });
    let var = variable_name(class, fields);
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
        if all_args.is_some() {
            return Ok(Plan::Args(fields.iter().map(|f| f.name.clone()).collect()));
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
    if all_args.is_some() {
        return Ok(Plan::Args(fields.iter().map(|f| f.name.clone()).collect()));
    }
    Err(format!(
        "class '{}' has neither a no-args constructor nor an all-args constructor matching its fields; add one first.",
        class.name
    ))
}

/// The local variable in `build()`: `userName`-style, never shadowing a field.
fn variable_name(class: &ClassInfo, fields: &[Field]) -> String {
    let mut var = decapitalize(&class.name);
    if is_keyword(&var) || fields.iter().any(|f| f.name == var) {
        var = "instance".into();
    }
    if fields.iter().any(|f| f.name == var) {
        var = "result".into();
    }
    var
}

/// Fluent method name for a field under the configured prefix.
fn fluent_name(field: &str, prefix: &str) -> String {
    if prefix.is_empty() { field.to_owned() } else { format!("{prefix}{}", capitalize(field)) }
}

fn check_method_names(class: &ClassInfo, opts: &Options, standalone: bool) -> Result<Vec<(String, String, String)>, String> {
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
        if standalone && m == opts.factory_name {
            return Err(format!(
                "field '{}' would produce a method '{m}' that collides with the factory method; change the factory method name or the prefix in settings.",
                f.name
            ));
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
    if class.inner_classes.iter().any(|n| n == &opts.builder_class_name) {
        return Err(format!(
            "class '{}' already contains a class named '{}'; remove it or change the builder class name in settings.",
            class.name, opts.builder_class_name
        ));
    }
    let methods = check_method_names(class, opts, false)?;
    let plan = plan(class, opts, false)?;
    let tp = &class.type_params;
    let builder_ref = format!("{}{tp}", opts.builder_class_name);
    let outer_ref = format!("{}{tp}", class.name);
    let diamond = if tp.is_empty() { "" } else { "<>" };

    let class_indent = line_indent(&src.text, src.byte_of(class.decl_start)).to_owned();
    let unit = indent_unit(src, class, &class_indent);
    let i1 = format!("{class_indent}{unit}");
    let i2 = format!("{i1}{unit}");
    let i3 = format!("{i2}{unit}");

    let mut lines: Vec<String> = Vec::new();
    let has_factory = opts.generate_factory && !class.methods.iter().any(|m| m.name == opts.factory_name);
    if has_factory {
        let tp_space = if tp.is_empty() { String::new() } else { format!("{tp} ") };
        lines.push(format!("{i1}public static {tp_space}{builder_ref} {}() {{", opts.factory_name));
        lines.push(format!("{i2}return new {}{diamond}();", opts.builder_class_name));
        lines.push(format!("{i1}}}"));
        lines.push(String::new());
    }
    lines.push(format!("{i1}public static final class {}{tp} {{", opts.builder_class_name));
    for f in fields {
        lines.push(format!("{i2}private {} {};", f.ty, f.name));
    }
    lines.push(String::new());
    if opts.private_constructor {
        lines.push(format!("{i2}private {}() {{", opts.builder_class_name));
        lines.push(format!("{i2}}}"));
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
    let code = lines.join("\n") + "\n";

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
    Ok(Inner { insert_at, text, code })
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
    let builder_name = format!("{}{}", class.name, opts.builder_class_name);
    let methods = check_method_names(class, opts, true)?;
    let plan = plan(class, opts, true)?;
    let tp = &class.type_params;
    let builder_ref = format!("{builder_name}{tp}");
    let outer_ref = format!("{}{tp}", class.name);
    let diamond = if tp.is_empty() { "" } else { "<>" };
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
    lines.push(format!("public final class {builder_name}{tp} {{"));
    for f in fields {
        lines.push(format!("{i1}private {} {};", f.ty, f.name));
    }
    lines.push(String::new());
    if opts.private_constructor {
        lines.push(format!("{i1}private {builder_name}() {{"));
        lines.push(format!("{i1}}}"));
        lines.push(String::new());
    }
    let tp_space = if tp.is_empty() { String::new() } else { format!("{tp} ") };
    lines.push(format!("{i1}public static {tp_space}{builder_ref} {}() {{", opts.factory_name));
    lines.push(format!("{i2}return new {builder_name}{diamond}();"));
    lines.push(format!("{i1}}}"));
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
    Ok(Standalone { file_name: format!("{builder_name}.java"), text: lines.join("\n") + "\n" })
}

fn render_build(lines: &mut Vec<String>, plan: &Plan, outer_ref: &str, outer_name: &str, diamond: &str, indent: &str) {
    match plan {
        Plan::Args(args) => {
            lines.push(format!("{indent}return new {outer_name}{diamond}({});", args.join(", ")));
        }
        Plan::Assign { var, lines: stmts } => {
            lines.push(format!("{indent}{outer_ref} {var} = new {outer_name}{diamond}();"));
            for s in stmts {
                lines.push(format!("{indent}{s}"));
            }
            lines.push(format!("{indent}return {var};"));
        }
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
    fn existing_builder_or_factory() {
        let text = "class User {\n    private String name;\n    public static Builder builder() { return null; }\n    static class Builder {}\n}\n";
        let src = Source::parse(text);
        let err = inner(&src, &src.classes[0], &opts()).unwrap_err();
        assert!(err.contains("already contains"), "{err}");
        // Only the factory exists: it is not duplicated.
        let text2 = "class User {\n    private String name;\n    public static Object builder() { return null; }\n}\n";
        let src2 = Source::parse(text2);
        let inner2 = inner(&src2, &src2.classes[0], &opts()).unwrap();
        assert!(!inner2.code.contains("public static Builder builder()"));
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
    }
}