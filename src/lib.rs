//! Builder Generator for OpenIDEA: the Builder pattern for Java classes and
//! records, without a language server.
//!
//! - *Generate Inner Builder* inserts a `public static final class Builder`
//!   (fluent methods, `build()`, optional static factory) before the class's
//!   closing brace as one undoable change — also offered as a code action.
//! - *Generate Standalone Builder File* writes `<Class>Builder.java` next to
//!   the class (optional `project.write` grant).
//! - *Copy Builder Code* puts the inner builder on the clipboard (optional
//!   `clipboard` grant).
//!
//! The class at the cursor is used; `build()` prefers setters, then direct
//! field assignment, then an all-args constructor; records use the canonical
//! constructor. Options live in Settings › Plugins › Builder Generator.

pub mod generate;
pub mod java;
pub mod template;

use generate::Options;
use openidea_plugin::providers::{CodeAction, Document, Providers};
use openidea_plugin::text::{offset, position};
use openidea_plugin::{Error, Invocation, NotificationLevel, Plugin, Range, TextEdit, host, register_plugin};

#[derive(Default)]
pub struct BuilderGenerator;

fn options() -> Options {
    Options {
        style: host::setting_string("style").unwrap_or_else(|| "custom".into()),
        builder_class_name: host::setting_string("builderClassName").unwrap_or_else(|| "Builder".into()),
        method_prefix: host::setting_string("methodPrefix").unwrap_or_default(),
        generate_factory: host::setting_bool("generateFactoryMethod").unwrap_or(true),
        factory_name: host::setting_string("factoryMethodName").unwrap_or_else(|| "builder".into()),
        factory_location: host::setting_string("factoryLocation").unwrap_or_else(|| "class".into()),
        build_name: host::setting_string("buildMethodName").unwrap_or_else(|| "build".into()),
        build_var_name: host::setting_string("buildVarName").unwrap_or_default(),
        private_constructor: host::setting_bool("privateConstructor").unwrap_or(true),
        use_setters: host::setting_bool("useSetters").unwrap_or(true),
        template: host::setting_string("template").unwrap_or_default(),
    }
}

fn zh() -> bool {
    host::locale().starts_with("zh")
}

fn notify_ok(body: &str, body_zh: &str) {
    let (title, body) = if zh() { ("Builder 生成器", body_zh) } else { ("Builder Generator", body) };
    host::notify(NotificationLevel::Info, title, body);
}

/// The focused Java editor's document, parsed, with the class at the cursor.
fn parse_editor(
    editor: &openidea_plugin::TextEditor,
) -> Result<(openidea_plugin::Document, java::Source, usize), Error> {
    let path = editor.path();
    if editor.language() != "java" && !path.ends_with(".java") {
        return Err(Error::Invalid("open a Java file first".into()));
    }
    let doc = editor.document()?;
    let src = java::Source::parse(&doc.text);
    let cursor = editor
        .selections()?
        .first()
        .and_then(|r| offset(&doc.text, r.start))
        .unwrap_or(0);
    let class_index = src
        .class_at(cursor)
        .map(|c| src.classes.iter().position(|x| std::ptr::eq(x, c)).unwrap_or(0))
        .ok_or_else(|| Error::Invalid("no class found in this file".into()))?;
    Ok((doc, src, class_index))
}

impl BuilderGenerator {
    fn generate_inner(&self, ctx: &Invocation) -> Result<Option<String>, Error> {
        let editor = ctx.editor().ok_or_else(|| Error::Invalid("focus a Java editor first".into()))?;
        let opts = options();
        // Retried once if the user typed meanwhile.
        for _ in 0..2 {
            let (doc, src, ci) = parse_editor(&editor)?;
            let class = &src.classes[ci];
            let inner = generate::inner(&src, class, &opts).map_err(Error::Invalid)?;
            let (range, text) = if let Some(rep) = &inner.replace {
                let ok = host::confirm(
                    if zh() { "重新生成 Builder？" } else { "Regenerate builder?" },
                    &if zh() {
                        format!("类 '{}' 中已存在 {}。用新生成的代码替换它吗？", class.name, opts.builder_class_name)
                    } else {
                        format!(
                            "class '{}' already contains a {}. Replace it with a newly generated one?",
                            class.name, opts.builder_class_name
                        )
                    },
                )?;
                if !ok {
                    return Err(Error::Cancelled);
                }
                (Range::new(position(&doc.text, rep.start), position(&doc.text, rep.end)), rep.text.clone())
            } else {
                let at = position(&doc.text, inner.insert_at);
                (Range::new(at, at), inner.text)
            };
            let edit = TextEdit { range, text };
            match editor.apply_edits(doc.version, &[edit]) {
                Err(Error::Stale) => continue,
                other => {
                    other?;
                    notify_ok(
                        &format!("Generated {} for {}.", opts.builder_class_name, class.name),
                        &format!("已为 {} 生成 {}。", class.name, opts.builder_class_name),
                    );
                    return Ok(None);
                }
            }
        }
        Err(Error::Stale)
    }

    fn generate_standalone(&self, ctx: &Invocation) -> Result<Option<String>, Error> {
        let editor = ctx.editor().ok_or_else(|| Error::Invalid("focus a Java editor first".into()))?;
        let project = ctx.project().ok_or_else(|| Error::Invalid("open a project first".into()))?;
        let opts = options();
        let (_doc, src, ci) = parse_editor(&editor)?;
        let class = &src.classes[ci];
        let st = generate::standalone(&src, class, &opts).map_err(Error::Invalid)?;
        let path = editor.path();
        let dir = path.rsplit_once(['/', '\\']).map_or("", |(d, _)| d);
        let file = if dir.is_empty() { st.file_name.clone() } else { format!("{dir}/{}", st.file_name) };
        // Overwrite only with the user's OK; when the check itself is not
        // granted, ask before replacing anything.
        let exists = project.exists(&file);
        let ask = match exists {
            Ok(true) => true,
            Ok(false) => false,
            Err(_) => true,
        };
        if ask {
            let ok = host::confirm(
                if zh() { "生成独立 Builder 文件" } else { "Generate standalone builder file" },
                &format!(
                    "Write {}?{}",
                    file,
                    if exists.unwrap_or(false) { " An existing file will be replaced." } else { "" }
                ),
            )?;
            if !ok {
                return Err(Error::Cancelled);
            }
        }
        project.write_file(&file, &st.text)?;
        let _ = host::open_editor(&file, None);
        notify_ok(&format!("Wrote {file}."), &format!("已生成 {file}。"));
        Ok(None)
    }

    fn copy_builder(&self, ctx: &Invocation) -> Result<Option<String>, Error> {
        let editor = ctx.editor().ok_or_else(|| Error::Invalid("focus a Java editor first".into()))?;
        let opts = options();
        let (_doc, src, ci) = parse_editor(&editor)?;
        let class = &src.classes[ci];
        let inner = generate::inner(&src, class, &opts).map_err(Error::Invalid)?;
        host::copy_to_clipboard(inner.code.trim_end_matches('\n'))?;
        notify_ok(
            &format!("Builder code for {} copied.", class.name),
            &format!("已复制 {} 的 Builder 代码。", class.name),
        );
        Ok(None)
    }
}

impl Plugin for BuilderGenerator {
    fn run_command(&mut self, id: &str, ctx: &Invocation, _arg: Option<&str>) -> Result<Option<String>, Error> {
        match id {
            "generate" => self.generate_inner(ctx),
            "generate-standalone" => self.generate_standalone(ctx),
            "copy-builder" => self.copy_builder(ctx),
            _ => Err(Error::NotFound(format!("command {id}"))),
        }
    }
}

impl Providers for BuilderGenerator {
    fn code_actions(&mut self, doc: &Document, selection: Range) -> Vec<CodeAction> {
        if doc.language != "java" && !doc.path.ends_with(".java") {
            return Vec::new();
        }
        let src = java::Source::parse(&doc.text);
        let cursor = offset(&doc.text, selection.start).unwrap_or(0);
        let Some(class) = src.class_at(cursor) else { return Vec::new() };
        let opts = options();
        let Ok(inner) = generate::inner(&src, class, &opts) else { return Vec::new() };
        let (range, text, verb) = if let Some(rep) = &inner.replace {
            (
                Range::new(position(&doc.text, rep.start), position(&doc.text, rep.end)),
                rep.text.clone(),
                "Regenerate",
            )
        } else {
            let at = position(&doc.text, inner.insert_at);
            (Range::new(at, at), inner.text, "Generate")
        };
        vec![CodeAction {
            title: format!("{verb} Builder for '{}'", class.name),
            kind: Some("refactor".into()),
            preferred: false,
            edits: vec![(doc.path.clone(), vec![TextEdit { range, text }])],
            data: None,
        }]
    }
}

register_plugin!(BuilderGenerator, providers);

#[cfg(test)]
mod tests {
    use super::*;
    use openidea_plugin::Position;
    use openidea_plugin::mock::MockHost;

    const USER: &str = "package com.acme;\n\npublic class User {\n    private String name;\n    private int age;\n}\n";

    fn host() -> MockHost {
        MockHost::install().with_capabilities(&["editor.read", "editor.write", "project.read", "project.write", "clipboard"])
    }

    #[test]
    fn generate_inserts_one_undoable_change() {
        let host = host();
        host.open_editor("/project/src/User.java", "java", USER, &[(3, 0, 3, 0)]);
        let mut p = BuilderGenerator;
        assert_eq!(p.run_command("generate", &host.invocation(), None).unwrap(), None);
        let text = host.editor_text();
        assert!(text.contains("public static final class Builder {"));
        assert!(text.contains("public static Builder builder()"));
        assert!(text.contains("user.name = name;"));
        assert!(text.ends_with("    }\n}\n"));
        assert_eq!(host.editor_version(), 2, "one change");
        assert!(!host.notifications().is_empty());
    }

    #[test]
    fn generate_uses_the_class_at_the_cursor() {
        let text = "class Outer {\n    private int a;\n    static class Inner {\n        private String b;\n    }\n}\n";
        let host = host();
        let at = text.find("String b").unwrap();
        let line = text[..at].matches('\n').count() as u32;
        host.open_editor("/project/src/Outer.java", "java", text, &[(line, 0, line, 0)]);
        BuilderGenerator.run_command("generate", &host.invocation(), None).unwrap();
        let out = host.editor_text();
        assert!(out.contains("public Inner build()"));
        assert!(!out.contains("public Outer build()"));
    }

    #[test]
    fn generate_twice_asks_and_replaces() {
        let host = host();
        host.open_editor("/project/src/User.java", "java", USER, &[(3, 0, 3, 0)]);
        let mut p = BuilderGenerator;
        p.run_command("generate", &host.invocation(), None).unwrap();
        let once = host.editor_text();
        host.open_editor("/project/src/User.java", "java", &once, &[(3, 0, 3, 0)]);
        // Decline: nothing changes.
        host.answer_next_prompt(None);
        let err = p.run_command("generate", &host.invocation(), None).unwrap_err();
        assert!(matches!(err, Error::Cancelled), "{err:?}");
        assert_eq!(host.editor_text(), once);
        // Accept: the old builder is replaced, exactly one remains.
        host.answer_next_prompt(Some(&["ok"]));
        p.run_command("generate", &host.invocation(), None).unwrap();
        let twice = host.editor_text();
        assert_eq!(twice.matches("public static final class Builder").count(), 1);
        assert_eq!(twice.matches("public static Builder builder()").count(), 1);
        assert!(twice.contains("public Builder name(String name)"));
    }

    #[test]
    fn settings_change_the_output() {
        let host = host();
        host.set_setting("methodPrefix", "\"with\"");
        host.set_setting("builderClassName", "\"Bldr\"");
        host.set_setting("generateFactoryMethod", "false");
        host.open_editor("/project/src/User.java", "java", USER, &[(3, 0, 3, 0)]);
        BuilderGenerator.run_command("generate", &host.invocation(), None).unwrap();
        let text = host.editor_text();
        assert!(text.contains("public static final class Bldr {"));
        assert!(text.contains("public Bldr withName(String name)"));
        assert!(!text.contains("public static Bldr builder()"));
    }

    #[test]
    fn intellij_style_setting_end_to_end() {
        let host = host();
        host.set_setting("style", "\"intellij\"");
        let text = "class User {\n    private String name;\n    public void setName(String name) { this.name = name; }\n}\n";
        host.open_editor("/project/src/User.java", "java", text, &[(0, 0, 0, 0)]);
        BuilderGenerator.run_command("generate", &host.invocation(), None).unwrap();
        let out = host.editor_text();
        assert!(out.contains("public static Builder aUser()"));
        assert!(out.contains("public Builder setName(String name)"));
        assert!(out.contains("User data = new User();"));
        assert!(out.contains("data.setName(name);"));
        assert!(!out.contains("public static Builder builder()"));
    }

    #[test]
    fn template_setting_end_to_end() {
        let host = host();
        host.set_setting("style", "\"template\"");
        host.set_setting(
            "template",
            "\"public static final class {{Builder}} {\\n{{#fields}}\\n    private {{type}} {{name}};\\n{{/fields}}\\n\\n    public {{Class}} {{buildName}}() {\\n        {{buildBody}}\\n    }\\n}\\n\"",
        );
        host.open_editor("/project/src/User.java", "java", USER, &[(3, 0, 3, 0)]);
        BuilderGenerator.run_command("generate", &host.invocation(), None).unwrap();
        let out = host.editor_text();
        assert!(out.contains("public static final class Builder {"));
        assert!(out.contains("user.name = name;"));
        assert!(!out.contains("{{"), "no placeholders leak");
    }

    #[test]
    fn standalone_writes_a_file_and_opens_it() {
        let text = "package com.acme;\n\npublic class User {\n    private String name;\n    public void setName(String name) { this.name = name; }\n}\n";
        let host = host();
        host.add_file("src/User.java", text);
        host.open_editor("/project/src/User.java", "java", text, &[(2, 0, 2, 0)]);
        BuilderGenerator.run_command("generate-standalone", &host.invocation(), None).unwrap();
        let project = host::projects().unwrap().remove(0);
        let written = project.read_file("/project/src/UserBuilder.java").unwrap();
        assert!(written.starts_with("package com.acme;"));
        assert!(written.contains("public final class UserBuilder {"));
        assert!(written.contains("user.setName(name);"));
        // The source file is untouched; the new file is opened in the editor.
        assert_eq!(project.read_file("/project/src/User.java").unwrap(), text);
        assert!(host.editor_text().contains("public final class UserBuilder"));
    }

    #[test]
    fn standalone_without_grant_degrades() {
        let host = MockHost::install().with_capabilities(&["editor.read", "editor.write"]);
        let text = "class User {\n    private String name;\n    public User(String name) { this.name = name; }\n}\n";
        host.open_editor("/project/src/User.java", "java", text, &[(0, 0, 0, 0)]);
        host.answer_next_prompt(Some(&["ok"])); // the overwrite confirmation
        let err = BuilderGenerator.run_command("generate-standalone", &host.invocation(), None).unwrap_err();
        assert!(matches!(err, Error::Denied(_)), "{err:?}");
    }

    #[test]
    fn standalone_overwrite_needs_confirmation() {
        let host = host();
        let text = "class User {\n    private String name;\n    public User(String name) { this.name = name; }\n}\n";
        host.add_file("src/UserBuilder.java", "// old content\n");
        host.open_editor("/project/src/User.java", "java", text, &[(0, 0, 0, 0)]);
        // Decline: nothing is written.
        host.answer_next_prompt(None);
        let err = BuilderGenerator.run_command("generate-standalone", &host.invocation(), None).unwrap_err();
        assert!(matches!(err, Error::Cancelled), "{err:?}");
        let project = host::projects().unwrap().remove(0);
        assert_eq!(project.read_file("/project/src/UserBuilder.java").unwrap(), "// old content\n");
        // Accept: the file is replaced.
        host.answer_next_prompt(Some(&["ok"]));
        BuilderGenerator.run_command("generate-standalone", &host.invocation(), None).unwrap();
        assert!(project.read_file("/project/src/UserBuilder.java").unwrap().contains("public final class UserBuilder"));
    }

    #[test]
    fn copy_puts_code_on_the_clipboard() {
        let host = host();
        host.open_editor("/project/src/User.java", "java", USER, &[(3, 0, 3, 0)]);
        BuilderGenerator.run_command("copy-builder", &host.invocation(), None).unwrap();
        assert_eq!(host.editor_text(), USER, "nothing inserted");
        let clip = host.clipboard().unwrap();
        assert!(clip.starts_with("    public static Builder builder()"));
        assert!(clip.contains("public static final class Builder"));
        assert!(!clip.ends_with('\n'));
    }

    #[test]
    fn code_action_offers_the_inner_builder() {
        let _host = host();
        let doc = Document {
            path: "/project/src/User.java".into(),
            language: "java".into(),
            version: 1,
            text: USER.into(),
        };
        let actions = BuilderGenerator.code_actions(&doc, Range::new(Position::new(3, 4), Position::new(3, 4)));
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].title, "Generate Builder for 'User'");
        let (path, edits) = &actions[0].edits[0];
        assert_eq!(path, "/project/src/User.java");
        assert!(edits[0].text.contains("public static final class Builder"));
        // Not for other languages; with a builder there, offer regeneration.
        let mut other = doc.clone();
        other.language = "rust".into();
        other.path = "/project/src/a.rs".into();
        assert!(BuilderGenerator.code_actions(&other, Range::default()).is_empty());
        let with_builder = USER.replace("}\n", "    static class Builder {}\n}\n");
        let doc2 = Document { text: with_builder, ..doc };
        let actions = BuilderGenerator.code_actions(&doc2, Range::default());
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].title, "Regenerate Builder for 'User'");
        let (path, edits) = &actions[0].edits[0];
        assert_eq!(path, "/project/src/User.java");
        assert!(!edits[0].range.is_empty(), "a replacement range, not an insertion");
    }

    #[test]
    fn copy_works_even_with_an_existing_builder() {
        let host = host();
        let text = USER.replace("}\n", "    static class Builder {}\n}\n");
        host.open_editor("/project/src/User.java", "java", &text, &[(3, 0, 3, 0)]);
        BuilderGenerator.run_command("copy-builder", &host.invocation(), None).unwrap();
        assert_eq!(host.editor_text(), text, "nothing inserted");
        assert!(host.clipboard().unwrap().contains("public static final class Builder"));
    }

    #[test]
    fn non_java_and_empty_classes_are_rejected() {
        let host = host();
        host.open_editor("/project/src/a.txt", "text", "hello", &[(0, 0, 0, 0)]);
        let err = BuilderGenerator.run_command("generate", &host.invocation(), None).unwrap_err();
        assert!(matches!(err, Error::Invalid(_)));
        host.open_editor("/project/src/Empty.java", "java", "class Empty {}\n", &[(0, 0, 0, 0)]);
        let err = BuilderGenerator.run_command("generate", &host.invocation(), None).unwrap_err();
        assert!(matches!(err, Error::Invalid(_)));
    }

    #[test]
    fn record_command_end_to_end() {
        let host = host();
        let text = "public record Point(int x, int y) {}\n";
        host.open_editor("/project/src/Point.java", "java", text, &[(0, 0, 0, 0)]);
        BuilderGenerator.run_command("generate", &host.invocation(), None).unwrap();
        let out = host.editor_text();
        assert!(out.contains("return new Point(x, y);"));
        assert!(out.contains("public static Builder builder()"));
    }
}