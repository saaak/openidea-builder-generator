//! A minimal template engine for user-defined builder shapes.
//!
//! Syntax (mustache-like, deliberately small):
//!
//! - `{{Class}}` `{{class}}` `{{Builder}}` `{{var}}` `{{typeParams}}`
//!   `{{typeArgs}}` `{{diamond}}` `{{factoryName}}` `{{buildName}}` — scalar
//!   values. `{{typeParams}}` is the declaration form with bounds
//!   (`<T extends Number>`); `{{typeArgs}}` is the reference form (`<T>`).
//! - `{{#fields}} … {{/fields}}` — the lines between repeat per field, with
//!   `{{name}}` `{{Name}}` `{{type}}` `{{method}}` `{{setter}}` available.
//!   The tags must sit on their own lines.
//! - `{{buildBody}}` — the statements of `build()` (constructor choice,
//!   setters vs field assignment), spliced at the tag's indentation.
//! - `{{factory}}` — the static factory method block, same splicing; empty
//!   when factory generation is off.
//!
//! Unknown placeholders are an error, so typos surface instead of leaking
//! `{{…}}` into generated code.

pub struct FieldVars {
    pub name: String,
    pub capitalized: String,
    pub ty: String,
    pub method: String,
    /// The existing setter's name, or "" when the class has none.
    pub setter: String,
}

pub struct Vars {
    pub class: String,
    pub class_decap: String,
    pub builder: String,
    pub var: String,
    /// Declaration form, with bounds: `<T extends Number>`.
    pub type_params: String,
    /// Type-argument form, names only: `<T>`.
    pub type_args: String,
    pub diamond: String,
    pub factory_name: String,
    pub build_name: String,
    pub fields: Vec<FieldVars>,
    /// `build()` statements, all at the same (relative) level.
    pub build_body: Vec<String>,
    /// Factory method lines: signature, indented body, closing brace.
    pub factory: Vec<String>,
}

pub fn render(template: &str, v: &Vars) -> Result<String, String> {
    let lines: Vec<&str> = template.lines().collect();
    let out = render_lines(&lines, v, None)?;
    Ok(out.join("\n"))
}

fn render_lines(lines: &[&str], v: &Vars, field: Option<&FieldVars>) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();
        if trimmed == "{{#fields}}" {
            let Some(end) = lines[i + 1..].iter().position(|l| l.trim() == "{{/fields}}") else {
                return Err("{{#fields}} has no matching {{/fields}}".into());
            };
            let body = &lines[i + 1..i + 1 + end];
            for f in &v.fields {
                out.extend(render_lines(body, v, Some(f))?);
            }
            i += end + 2;
            continue;
        }
        if trimmed.starts_with("{{#") || trimmed.starts_with("{{/") {
            return Err(format!("unknown or misplaced section tag: {trimmed}"));
        }
        if line.contains("{{buildBody}}") {
            out.extend(splice(line, "{{buildBody}}", &v.build_body));
            i += 1;
            continue;
        }
        if line.contains("{{factory}}") {
            out.extend(splice(line, "{{factory}}", &v.factory));
            i += 1;
            continue;
        }
        out.push(substitute(line, v, field)?);
        i += 1;
    }
    Ok(out)
}

/// Replaces a block tag with its lines: the first lands where the tag was,
/// the rest keep the tag line's indentation. An empty block drops a
/// tag-only line entirely.
fn splice(line: &str, tag: &str, block: &[String]) -> Vec<String> {
    let indent = &line[..line.len() - line.trim_start().len()];
    if block.is_empty() {
        let rest = line.replace(tag, "");
        return if rest.trim().is_empty() { Vec::new() } else { vec![rest] };
    }
    let mut out = Vec::with_capacity(block.len());
    let first = line.replace(tag, &block[0]);
    out.push(first);
    for l in &block[1..] {
        out.push(format!("{indent}{l}"));
    }
    out
}

fn substitute(line: &str, v: &Vars, field: Option<&FieldVars>) -> Result<String, String> {
    let mut s = line.to_owned();
    for (key, value) in [
        ("{{Class}}", v.class.as_str()),
        ("{{class}}", v.class_decap.as_str()),
        ("{{Builder}}", v.builder.as_str()),
        ("{{var}}", v.var.as_str()),
        ("{{typeParams}}", v.type_params.as_str()),
        ("{{typeArgs}}", v.type_args.as_str()),
        ("{{diamond}}", v.diamond.as_str()),
        ("{{factoryName}}", v.factory_name.as_str()),
        ("{{buildName}}", v.build_name.as_str()),
    ] {
        s = s.replace(key, value);
    }
    if let Some(f) = field {
        for (key, value) in [
            ("{{name}}", f.name.as_str()),
            ("{{Name}}", f.capitalized.as_str()),
            ("{{type}}", f.ty.as_str()),
            ("{{method}}", f.method.as_str()),
            ("{{setter}}", f.setter.as_str()),
        ] {
            s = s.replace(key, value);
        }
    }
    if let Some(at) = s.find("{{") {
        let end = s[at..].find("}}").map(|e| at + e + 2).unwrap_or(s.len());
        return Err(format!("unknown placeholder {} (available: Class, class, Builder, var, typeParams, typeArgs, diamond, factoryName, buildName, buildBody, factory; inside {{{{#fields}}}}: name, Name, type, method, setter)", &s[at..end]));
    }
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars() -> Vars {
        Vars {
            class: "User".into(),
            class_decap: "user".into(),
            builder: "Builder".into(),
            var: "data".into(),
            type_params: String::new(),
            type_args: String::new(),
            diamond: String::new(),
            factory_name: "aUser".into(),
            build_name: "build".into(),
            fields: vec![
                FieldVars {
                    name: "name".into(),
                    capitalized: "Name".into(),
                    ty: "String".into(),
                    method: "setName".into(),
                    setter: "setName".into(),
                },
                FieldVars {
                    name: "age".into(),
                    capitalized: "Age".into(),
                    ty: "int".into(),
                    method: "setAge".into(),
                    setter: String::new(),
                },
            ],
            build_body: vec!["User data = new User();".into(), "data.setName(name);".into(), "data.age = age;".into(), "return data;".into()],
            factory: vec!["public static Builder aUser() {".into(), "    return new Builder();".into(), "}".into()],
        }
    }

    #[test]
    fn scalars_sections_and_blocks() {
        let t = "public static final class {{Builder}} {\n{{#fields}}\n    private {{type}} {{name}};\n{{/fields}}\n\n    {{factory}}\n{{#fields}}\n\n    public {{Builder}} {{method}}({{type}} {{name}}) {\n        this.{{name}} = {{name}};\n        return this;\n    }\n{{/fields}}\n\n    public {{Class}} {{buildName}}() {\n        {{buildBody}}\n    }\n}\n";
        let out = render(t, &vars()).unwrap();
        assert!(out.contains("    private String name;\n    private int age;"));
        assert!(out.contains("    public static Builder aUser() {\n        return new Builder();\n    }"));
        assert!(out.contains("    public Builder setName(String name)"));
        assert!(out.contains("    public Builder setAge(int age)"));
        assert!(out.contains("        User data = new User();\n        data.setName(name);\n        data.age = age;\n        return data;"));
        assert!(!out.contains("{{"));
    }

    #[test]
    fn empty_factory_drops_the_line() {
        let mut v = vars();
        v.factory = Vec::new();
        let out = render("class X {\n    {{factory}}\n    int a;\n}\n", &v).unwrap();
        assert_eq!(out, "class X {\n    int a;\n}");
    }

    #[test]
    fn unknown_placeholder_is_an_error() {
        let err = render("{{nope}}", &vars()).unwrap_err();
        assert!(err.contains("{{nope}}"), "{err}");
        let err = render("{{#fields}}\n{{typo}}\n{{/fields}}", &vars()).unwrap_err();
        assert!(err.contains("{{typo}}"), "{err}");
        assert!(render("{{#fields}}\n{{name}}\n", &vars()).unwrap_err().contains("{{/fields}}"));
    }

    #[test]
    fn field_vars_only_inside_sections() {
        assert!(render("{{name}}", &vars()).is_err());
        let out = render("{{#fields}}\n{{name}}={{setter}}\n{{/fields}}", &vars()).unwrap();
        assert_eq!(out, "name=setName\nage=");
    }

    #[test]
    fn type_params_declaration_vs_type_args_reference() {
        let mut v = vars();
        v.type_params = "<T extends Number>".into();
        v.type_args = "<T>".into();
        let out = render("class {{Builder}}{{typeParams}} { {{Class}}{{typeArgs}} x; }", &v).unwrap();
        assert_eq!(out, "class Builder<T extends Number> { User<T> x; }");
    }
}