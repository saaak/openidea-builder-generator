# Builder Generator for OpenIDEA

为 Java 类和 record 生成 Builder 模式代码的 [OpenIDEA](https://github.com/l0ng-ai/openidea) 插件。
An [OpenIDEA](https://github.com/l0ng-ai/openidea) plugin that generates the Builder pattern for Java classes and records — no language server needed.

> 插件 id：`saaak.builder-generator`（发布前请把 publisher 前缀改成你自己的，见下文「发布」）。
> Plugin id: `saaak.builder-generator` (change the publisher prefix to your own before publishing; see *Publishing*).

## 功能 / Features

把光标放在类里（嵌套类也可以，取光标所在的最内层类），然后：

| 命令 | 作用 |
| --- | --- |
| **Builder Generator: Generate Inner Builder**（`Ctrl+Alt+B` / `⌘⌥B`） | 在类的右花括号前插入 `public static final class Builder`：链式赋值方法、`build()`、可选的静态工厂 `builder()`。一次可撤销的编辑。 |
| **Builder Generator: Generate Standalone Builder File** | 在同目录生成独立的 `UserBuilder.java`（同包、复制 import），覆盖已有文件前会询问。需要可选的 `project.write` 权限。 |
| **Builder Generator: Copy Builder Code** | 只把内部 Builder 代码复制到剪贴板，不动编辑器。需要可选的 `clipboard` 权限。 |

也在编辑器右键菜单 **Builder Generator** 子菜单、Find Action（`⌘⇧A` / `Ctrl+Shift+A`）里，
并作为 **Alt+Enter 代码操作**（“Generate Builder for 'User'”）出现。

Put the caret inside a class (the innermost class at the cursor wins, nested classes included), then run one of the commands above. They live in the editor context menu under **Builder Generator**, in Find Action, and as an **Alt+Enter code action**.

### build() 的构造策略 / How build() creates the instance

按优先级 / in order of preference:

1. **record** → 规范构造器 `return new Point(x, y);` / the canonical constructor.
2. **无参构造器**（显式声明或隐式默认）→ `new User()` 后逐字段赋值：有 `setXxx` 就用 setter（可在设置里关闭），否则直接字段赋值（内部 Builder 可以访问私有字段）。/ a no-args constructor, then per field: an existing setter (configurable), else direct field assignment (a nested builder may access private fields).
3. **全参构造器**（参数类型与字段一一对应）→ `return new User(name, age);`。/ an all-args constructor whose parameter types match the fields.

`final` 字段没有 setter 时必须有全参构造器；独立 Builder 不能访问私有字段，所以每个字段都要有 setter，或者类有全参构造器。都不满足时会给出明确的错误提示，而不是生成编译不过的代码。
Final fields without setters need an all-args constructor. A standalone builder cannot touch private fields, so it needs setters for every field or an all-args constructor. When neither works you get a clear error instead of code that does not compile.

### 支持 / Supported

- 类与 record；泛型类（`Box<T>` → `Builder<T>`）；嵌套类（内部模式）。/ Classes and records; generic classes; nested classes (inner mode).
- 字段解析忽略注释、字符串、文本块；识别泛型/数组类型、多声明符（`int a, b[]`）、注解、`static` 排除。/ Comment/string/text-block aware field parsing; generics, arrays, multiple declarators, annotations; static fields excluded.
- 已有同名 Builder 时询问是否重新生成，确认后原位替换（一次可撤销编辑）；Alt+Enter 显示 Regenerate Builder；已有同名工厂方法时跳过工厂。/ An existing builder triggers a regenerate confirmation and is replaced in place (one undoable edit); Alt+Enter shows Regenerate Builder; an existing factory method is not duplicated.
- 跟随文件缩进（空格或 Tab）。/ Keeps the file's indentation (spaces or tabs).

### 风格 / Styles

Settings › Plugins › Builder Generator › **Builder style**：

| 风格 | 形状 |
| --- | --- |
| `custom`（默认） | 用下方各项选项自由组合：方法前缀（无/`with`/`set`）、工厂位置（类上/Builder 内/不生成）、工厂名（支持 `{{Class}}`/`{{class}}` 占位符，如 `a{{Class}}` → `aUser`）、build 变量名（如 `data`，留空按类名推导）。 |
| `intellij` | 经典 IntelliJ Builder 插件样式：工厂在 Builder 内部 `aUser()`/`anOrder()`（元音开头用 an，U 读 "yoo" 算辅音）、`setXxx` 链式方法、build 变量 `data`、类上不加工厂。 |
| `fluent` | `withXxx` 方法 + 类上的 `builder()` 工厂。 |
| `template` | 完全自定义模板（见下）。 |

`intellij` 风格输出示例 / example output:

```java
public static final class Builder {
    private Integer code;
    private List<PartnerUserCouponView> coupons;

    private Builder() {
    }

    public static Builder aPartnerUserCouponResponseData() {
        return new Builder();
    }

    public Builder setCode(Integer code) {
        this.code = code;
        return this;
    }
    // …

    public PartnerUserCouponResponseData build() {
        PartnerUserCouponResponseData data = new PartnerUserCouponResponseData();
        data.setCode(code);
        data.setCoupons(coupons);
        return data;
    }
}
```

### 自定义模板 / Custom templates

`template` 风格下，在设置的 **Builder template** 里写模板（从第 0 列写起，插入时自动缩进到类内）：

- 标量：`{{Class}}` `{{class}}` `{{Builder}}` `{{var}}` `{{typeParams}}`（声明形式，含边界）`{{typeArgs}}`（引用形式，仅参数名）`{{diamond}}` `{{factoryName}}` `{{buildName}}`
- 字段循环：`{{#fields}} … {{/fields}}`（标签独占一行），内部可用 `{{name}}` `{{Name}}` `{{type}}` `{{method}}`（按前缀生成的链式方法名）`{{setter}}`（已有 setter 名，没有则空）
- 块：`{{buildBody}}` 嵌入 build() 的语句（构造器/setter 策略仍由插件保证正确）；`{{factory}}` 嵌入工厂方法块
- 未知占位符会报错，不会把 `{{…}}` 漏进生成代码

Write the template at column 0; it is indented into the class on insert. `{{buildBody}}` keeps the plugin's constructor/setter strategy, so templates cannot produce code that does not compile. Unknown placeholders are an error.

复现 IntelliJ 风格的模板示例 / a template reproducing the IntelliJ shape:

```
public static final class {{Builder}} {
{{#fields}}
    private {{type}} {{name}};
{{/fields}}

    private {{Builder}}() {
    }

    {{factory}}
{{#fields}}

    public {{Builder}} {{method}}({{type}} {{name}}) {
        this.{{name}} = {{name}};
        return this;
    }
{{/fields}}

    public {{Class}} {{buildName}}() {
        {{buildBody}}
    }
}
```

（配合 custom 选项：前缀 `set`、工厂位置 `builder`、工厂名 `a{{Class}}`、变量名 `data`。）

### 设置 / Settings

Settings › Plugins › Builder Generator：Builder 类名、方法前缀（无 / `with` / `set`）、是否生成静态工厂、工厂方法名、build 方法名、私有构造器、build() 是否优先用 setter。
Builder class name, method prefix (none / `with` / `set`), factory generation and name, build method name, private constructor, setter preference.

### 局限 / Limitations

- 文本级解析，不做跨文件解析：不包含父类字段；不处理 Lombok 注解展开。/ Text-level parsing: no superclass fields, no Lombok expansion.
- 独立模式不支持嵌套类（访问不到）。/ Standalone mode rejects nested classes.
- 枚举与接口不支持。/ Enums and interfaces are not supported.

## 权限 / Permissions

| 能力 | 必需? | 用途 / Why |
| --- | --- | --- |
| `editor.read` | 必需 / required | 读取当前 Java 文件与光标位置。/ Read the focused Java file and caret. |
| `editor.write` | 必需 / required | 插入生成的 Builder（一次可撤销编辑）。/ Insert the builder as one undoable edit. |
| `project.read` | 可选 / optional | 独立模式：检查目标文件是否已存在、生成后打开它。/ Standalone mode: check for an existing file, open the result. |
| `project.write` | 可选 / optional | 独立模式：写入 `UserBuilder.java`。拒绝后其余功能照常。/ Standalone mode: write the new file. Everything else works without it. |
| `clipboard` | 可选 / optional | 「复制 Builder 代码」命令。/ The copy command only. |

不联网、不运行外部进程。/ No network, no processes.

## 安装 / Install

签名包直接「Install from Disk」会被拒（`unknown publisher "saaak"`）：IDE 只信任市场索引里注册过的 publisher。两种办法：

A signed package is refused by *Install from Disk* (`unknown publisher`): the IDE only trusts publishers registered in its marketplace index. Two ways:

**A. 未签名包（最简单）/ unsigned package (simplest)**

`saaak.builder-generator-0.2.2-unsigned.oiplugin`（`openidea-plugin pack .` 不带 `--key` 生成）→ Settings › Plugins › **Install from Disk**，接受「未签名」警告即可。
Install the unsigned package from disk and accept the unsigned warning.

**B. 自托管市场（保留签名验证）/ self-hosted market (keeps signature verification)**

`market/` 里有 `index.json`（已注册 `saaak` publisher，并合并了官方索引，官方/社区插件照常可见）和签名包。
Settings › Plugins › 齿轮菜单 › **Plugin Repository…** → 填 `market/` 文件夹的绝对路径 → **Marketplace** 标签页里安装 Builder Generator。
Point the IDE's *Plugin Repository…* at the `market/` folder, then install from the Marketplace tab.

开发时也可以 `openidea-plugin link` 免安装加载。/ For development, `openidea-plugin link` loads the folder without installing.

## 构建 / Build

需要 Rust（rustup）与 `wasm32-wasip2` 目标。/ Requires Rust via rustup and the `wasm32-wasip2` target.

```sh
rustup target add wasm32-wasip2
cargo test                      # 38 unit tests against the SDK mock host
cargo build --release --target wasm32-wasip2
mkdir -p dist && cp target/wasm32-wasip2/release/openidea_builder_generator.wasm dist/plugin.wasm
```

用官方工具校验并链接进 IDE 开发：/ Validate and link into the IDE for development:

```sh
cargo install --locked --git https://github.com/l0ng-ai/openidea --tag v0.1.56 ide-host --bin openidea-plugin
openidea-plugin check           # validates manifest + component exactly as installing would
openidea-plugin link            # Settings › Plugins › Linked for development → Allow
```

改动代码后 `openidea-plugin build`（等价于上面的 build+copy+check），再在 Settings › Plugins 里 **Reload from disk**。
After changes run `openidea-plugin build`, then **Reload from disk** in Settings › Plugins.

## 发布 / Publishing

本地已生成签名包与自托管索引（密钥 `saaak.key` 不入库）：
A signed package and a self-hosted index are generated locally (the secret `saaak.key` stays out of git):

```sh
openidea-plugin pack . --key saaak.key --publisher saaak   # → saaak.builder-generator-0.1.0.oiplugin
openidea-plugin index . --publisher saaak --name saaak --key saaak.key --out marketplace-index.json
```

上架官方市场 / to list on the official marketplace:

1. 把 `plugin.toml` 的 id 前缀改成你的 publisher（如 `alice.builder-generator`）。/ Change the id prefix in `plugin.toml` to your publisher.
2. `openidea-plugin keygen alice.key`，`openidea-plugin pack . --key alice.key --publisher alice`。
3. 把 `.oiplugin` 附到你仓库的 release，向 [l0ng-ai/openidea-plugins](https://github.com/l0ng-ai/openidea-plugins) 提 PR：`publishers/<id>.toml` + `plugins/<id>.builder-generator.toml`（含 SHA-256，`suggest = ["pom.xml", "build.gradle", "build.gradle.kts"]`）。

## 许可 / License

Apache-2.0. 基于 OpenIDEA Rust SDK（Apache-2.0）。/ Built on the OpenIDEA Rust SDK (Apache-2.0).