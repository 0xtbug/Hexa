//! Keeps `docs/plugins/api.md` true: the page is made from the WIT files,
//! the SDK's event methods and the sample code in `docs/plugins/samples`.
//! After changing any of them, run
//! `UPDATE_DOCS=1 cargo test -p hexa-plugin-runtime --test api_docs`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: a panic is a test failure"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::PathBuf;

use hexa_plugin_runtime::Permission;
use wit_parser::{Docs, Function, Interface, Resolve, Type, TypeDefKind};

/// The page's sections, in reading order, and their interfaces.
const SECTIONS: &[(&str, &[&str])] = &[
    ("Basics", &["host", "commands", "storage", "timers"]),
    (
        "What the user sees",
        &["ui", "pages", "appearance", "theme", "decorations"],
    ),
    (
        "Sessions and terminals",
        &["sessions", "terminal", "terminals"],
    ),
    (
        "Servers",
        &["remote", "sftp", "forwards", "hosts", "secrets", "snippets"],
    ),
    ("This PC", &["local", "programs", "clipboard", "files"]),
    (
        "The network and other plugins",
        &["http", "sockets", "messages"],
    ),
];

/// The headings of `behavior.md` that say more about an interface.
const MORE: &[(&str, &[&str])] = &[
    (
        "ui",
        &[
            "Panels",
            "More widgets",
            "Layout",
            "Tabs",
            "Menus and title bar buttons",
        ],
    ),
    ("commands", &["Shortcuts"]),
    ("pages", &["Hexa's pages"]),
    (
        "appearance",
        &["Hexa's look", "Window background and themes"],
    ),
    ("sessions", &["Opening and closing sessions"]),
    (
        "terminal",
        &[
            "Reading terminals",
            "Typing into terminals",
            "Typing the password",
            "Checking typed lines",
            "Marking text",
        ],
    ),
    ("terminals", &["Terminals"]),
    ("remote", &["Commands on servers"]),
    ("sftp", &["Files on servers"]),
    ("forwards", &["Port forwarding"]),
    (
        "hosts",
        &["Saved hosts", "Host groups", "Changing saved hosts"],
    ),
    ("secrets", &["Saved passwords"]),
    ("snippets", &["Snippets"]),
    ("programs", &["Programs on this PC"]),
    ("clipboard", &["Clipboard"]),
    ("files", &["Files", "Files in the SFTP tab"]),
    ("http", &["HTTP", "Servers the user approves"]),
    ("sockets", &["Sockets"]),
    ("messages", &["Messages"]),
];

const INTRO: &str = "\
# API reference

Every call and event of plugin API 0.9, with the names of the Rust SDK. New
here? Start with [Your first plugin](first-plugin.md).

- A call that has to wait (for a server, a file, or the user's answer)
  returns a request id at once. The answer comes later to the `on_…` method
  named with it, with the same id; `requests::Pending` helps to match them.
- Every call that can fail returns `Result<_, String>` with a reason you can
  show or log. A call without its permission fails that way too.
- \"Permission\" names what to put under `[permissions]` in `plugin.toml`; see
  [the manifest](manifest.md).
- All of it is under `hexa_plugin_sdk::`, such as
  `hexa_plugin_sdk::terminal::watch`.

This page is made from the source by a test, so it can't fall behind. The
sample code is built in CI.
";

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

fn read(path: &str) -> String {
    let path = root().join(path);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        .replace("\r\n", "\n")
}

/// A link to a heading of `behavior.md`, which must be there.
fn behavior_link(heading: &str) -> String {
    let page = read("docs/plugins/behavior.md");
    assert!(
        page.lines()
            .any(|l| l.trim_start_matches('#') == format!(" {heading}")),
        "behavior.md has no heading {heading:?}"
    );
    let anchor: String = heading
        .to_lowercase()
        .replace(' ', "-")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .collect();
    format!("[{heading}](behavior.md#{anchor})")
}

fn snake(name: &str) -> String {
    name.replace('-', "_")
}

fn camel(name: &str) -> String {
    name.split('-')
        .map(|part| {
            let (first, rest) = part.split_at(1);
            first.to_uppercase() + rest
        })
        .collect()
}

/// One `on_…` method of the SDK's `Plugin` trait.
struct Method {
    /// Such as `on_timer(id: u32)`.
    signature: String,
    docs: String,
}

/// The SDK's methods by name, and the method each WIT event goes to.
fn methods(sdk: &str) -> (BTreeMap<String, Method>, BTreeMap<String, String>) {
    let mut found = BTreeMap::new();
    let mut docs = Vec::new();
    for line in sdk.lines() {
        let line = line.trim();
        if let Some(doc) = line.strip_prefix("///") {
            docs.push(doc.trim().to_string());
        } else if let Some(rest) = line.strip_prefix("fn on_") {
            let signature = format!("on_{}", rest.trim_end_matches('{').trim_end());
            let name = signature.split('(').next().unwrap().to_string();
            let docs = std::mem::take(&mut docs).join(" ");
            found.insert(name, Method { signature, docs });
        } else {
            docs.clear();
        }
    }
    let mut events = BTreeMap::new();
    for part in sdk.split("Event::").skip(1) {
        let Some((case, rest)) = part.split_once("=>") else {
            continue;
        };
        let case = case.split('(').next().unwrap().trim();
        if let Some((_, rest)) = rest.split_once("P::on_") {
            let method = rest.split('(').next().unwrap();
            let kebab = case
                .chars()
                .enumerate()
                .fold(String::new(), |mut s, (i, c)| {
                    if c.is_uppercase() && i > 0 {
                        s.push('-');
                    }
                    s.extend(c.to_lowercase());
                    s
                });
            events.insert(kebab, format!("on_{method}"));
        }
    }
    (found, events)
}

/// Turns WIT names in documentation into the SDK's.
struct Names {
    permissions: BTreeSet<&'static str>,
    /// `interface.function` or `interface.type` to its Rust path.
    paths: BTreeMap<String, String>,
    /// Functions, fields and cases on their own.
    plain: BTreeMap<String, String>,
    events: BTreeMap<String, String>,
}

impl Names {
    fn new(resolve: &Resolve, events: BTreeMap<String, String>) -> Names {
        let mut paths = BTreeMap::new();
        let mut plain = BTreeMap::new();
        for (_, interface) in resolve.interfaces.iter() {
            let module = snake(interface.name.as_deref().unwrap());
            for name in interface.functions.keys() {
                paths.insert(
                    format!("{}.{name}", interface.name.as_deref().unwrap()),
                    format!("{module}::{}", snake(name)),
                );
                plain.insert(name.clone(), snake(name));
            }
            for (name, id) in &interface.types {
                paths.insert(
                    format!("{}.{name}", interface.name.as_deref().unwrap()),
                    format!("{module}::{}", camel(name)),
                );
                match &resolve.types[*id].kind {
                    TypeDefKind::Record(r) => {
                        for f in &r.fields {
                            plain.insert(f.name.clone(), snake(&f.name));
                        }
                    }
                    TypeDefKind::Enum(e) => {
                        for c in &e.cases {
                            plain.entry(c.name.clone()).or_insert(camel(&c.name));
                        }
                    }
                    TypeDefKind::Variant(v) => {
                        for c in &v.cases {
                            plain.entry(c.name.clone()).or_insert(camel(&c.name));
                        }
                    }
                    _ => {}
                }
            }
        }
        Names {
            permissions: Permission::ALL.iter().map(|p| p.as_str()).collect(),
            paths,
            plain,
            events,
        }
    }

    fn token(&self, token: &str) -> String {
        if self.permissions.contains(token) || token == "network-ask" {
            return token.to_string();
        }
        match token {
            "run-command" => return "run_command".into(),
            "on-event" => return "on_…".into(),
            _ => {}
        }
        let (name, args) = match token.split_once('(') {
            Some((name, args)) => (name, format!("({args}")),
            None => (token, String::new()),
        };
        if let Some(event) = name.strip_prefix("event.") {
            let method = self.events.get(event);
            return method
                .unwrap_or_else(|| panic!("no method for the event {event}"))
                .clone();
        }
        if let Some(event) = self.events.get(name).filter(|_| name.contains('-')) {
            return event.clone();
        }
        let known = self.paths.get(name).or_else(|| self.plain.get(name));
        known.map(|k| k.clone() + &args).unwrap_or(token.into())
    }

    /// The documentation with its names in backticks turned.
    fn docs(&self, docs: &Docs) -> String {
        let text = docs.contents.as_deref().unwrap_or("").trim();
        // Fenced or indented blocks don't occur; every backtick is a name.
        text.split('`')
            .enumerate()
            .map(|(i, part)| match i % 2 {
                1 => format!("`{}`", self.token(part)),
                _ => part.to_string(),
            })
            .collect()
    }

    fn line(&self, docs: &Docs) -> String {
        self.docs(docs)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }
}

struct Page<'a> {
    resolve: &'a Resolve,
    names: Names,
    methods: BTreeMap<String, Method>,
    out: String,
}

impl Page<'_> {
    /// The Rust type, as a field or a result holds it.
    fn owned(&self, ty: &Type, here: &str) -> String {
        match ty {
            Type::Bool => "bool".into(),
            Type::U8 => "u8".into(),
            Type::U16 => "u16".into(),
            Type::U32 => "u32".into(),
            Type::U64 => "u64".into(),
            Type::S32 => "i32".into(),
            Type::S64 => "i64".into(),
            Type::F32 => "f32".into(),
            Type::String => "String".into(),
            Type::Id(id) => {
                let def = &self.resolve.types[*id];
                if let Some(name) = &def.name {
                    return self.type_path(*id, name, here);
                }
                match &def.kind {
                    TypeDefKind::List(t) => format!("Vec<{}>", self.owned(t, here)),
                    TypeDefKind::Option(t) => format!("Option<{}>", self.owned(t, here)),
                    TypeDefKind::Tuple(t) => {
                        let all: Vec<_> = t.types.iter().map(|t| self.owned(t, here)).collect();
                        format!("({})", all.join(", "))
                    }
                    TypeDefKind::Result(r) => {
                        let side = |t: &Option<Type>| match t {
                            Some(t) => self.owned(t, here),
                            None => "()".into(),
                        };
                        format!("Result<{}, {}>", side(&r.ok), side(&r.err))
                    }
                    other => panic!("a type this page can't show yet: {other:?}"),
                }
            }
            other => panic!("a type this page can't show yet: {other:?}"),
        }
    }

    /// A named type, with its module unless it is this one's.
    fn type_path(&self, id: wit_parser::TypeId, name: &str, here: &str) -> String {
        let mut id = id;
        while let TypeDefKind::Type(Type::Id(next)) = &self.resolve.types[id].kind {
            id = *next;
        }
        let wit_parser::TypeOwner::Interface(owner) = self.resolve.types[id].owner else {
            panic!("{name} has no interface");
        };
        let owner = self.resolve.interfaces[owner].name.as_deref().unwrap();
        if owner == here {
            camel(name)
        } else {
            format!("{}::{}", snake(owner), camel(name))
        }
    }

    /// Whether the SDK passes it by value: nothing in it is on the heap.
    fn is_copy(&self, ty: &Type) -> bool {
        let Type::Id(id) = ty else {
            return !matches!(ty, Type::String);
        };
        match &self.resolve.types[*id].kind {
            TypeDefKind::Type(t) | TypeDefKind::Option(t) => self.is_copy(t),
            TypeDefKind::Record(r) => r.fields.iter().all(|f| self.is_copy(&f.ty)),
            TypeDefKind::Variant(v) => v.cases.iter().flat_map(|c| &c.ty).all(|t| self.is_copy(t)),
            TypeDefKind::Tuple(t) => t.types.iter().all(|t| self.is_copy(t)),
            TypeDefKind::Enum(_) => true,
            _ => false,
        }
    }

    /// The Rust type of a parameter.
    fn param(&self, ty: &Type, here: &str) -> String {
        if self.is_copy(ty) {
            return self.owned(ty, here);
        }
        if let Type::Id(id) = ty
            && self.resolve.types[*id].name.is_none()
        {
            match &self.resolve.types[*id].kind {
                TypeDefKind::List(t) => return format!("&[{}]", self.owned(t, here)),
                TypeDefKind::Option(t) => return format!("Option<{}>", self.param(t, here)),
                _ => {}
            }
        }
        match self.owned(ty, here).as_str() {
            "String" => "&str".into(),
            other => format!("&{other}"),
        }
    }

    fn signature(&self, f: &Function, here: &str) -> String {
        let params: Vec<_> = f
            .params
            .iter()
            .map(|p| format!("{}: {}", snake(&p.name), self.param(&p.ty, here)))
            .collect();
        let result = match &f.result {
            Some(t) => format!(" -> {}", self.owned(t, here)),
            None => String::new(),
        };
        format!(
            "{}::{}({}){result}",
            snake(here),
            snake(&f.name),
            params.join(", ")
        )
    }

    fn interface(&mut self, name: &str, level: &str) {
        let interface = self.find(name).clone();
        writeln!(self.out, "\n{level} {name}\n").unwrap();
        writeln!(self.out, "{}", self.names.docs(&interface.docs)).unwrap();
        if name != "types" {
            let sample = read(&format!("docs/plugins/samples/src/{name}.rs"));
            writeln!(self.out, "\n```rust\n{}\n```", sample.trim()).unwrap();
        }
        if let Some((_, headings)) = MORE.iter().find(|(i, _)| *i == name) {
            let links: Vec<_> = headings.iter().map(|h| behavior_link(h)).collect();
            writeln!(self.out, "\nMore: {}.", links.join(", ")).unwrap();
        }
        for f in interface.functions.values() {
            let signature = self.signature(f, name);
            writeln!(self.out, "\n#### `{}::{}`\n", snake(name), snake(&f.name)).unwrap();
            writeln!(self.out, "```rust\n{signature}\n```").unwrap();
            let docs = self.names.docs(&f.docs);
            if !docs.is_empty() {
                writeln!(self.out, "\n{docs}").unwrap();
            }
        }
        self.types(&interface, name);
    }

    fn find(&self, name: &str) -> &Interface {
        self.resolve
            .interfaces
            .iter()
            .map(|(_, i)| i)
            .find(|i| i.name.as_deref() == Some(name))
            .unwrap_or_else(|| panic!("no interface {name}"))
    }

    fn types(&mut self, interface: &Interface, here: &str) {
        for (name, id) in &interface.types {
            let def = &self.resolve.types[*id];
            let (kind, rows): (_, Vec<(String, String)>) = match &def.kind {
                TypeDefKind::Record(r) => (
                    "struct",
                    r.fields
                        .iter()
                        .map(|f| {
                            let ty = self.owned(&f.ty, here);
                            (
                                format!("{}: {ty}", snake(&f.name)),
                                self.names.line(&f.docs),
                            )
                        })
                        .collect(),
                ),
                TypeDefKind::Enum(e) => (
                    "enum",
                    e.cases
                        .iter()
                        .map(|c| (camel(&c.name), self.names.line(&c.docs)))
                        .collect(),
                ),
                TypeDefKind::Variant(v) => (
                    "enum",
                    v.cases
                        .iter()
                        .map(|c| {
                            let ty = c.ty.as_ref().map(|t| self.owned(t, here));
                            let ty = ty.map(|t| format!("({t})")).unwrap_or_default();
                            (camel(&c.name) + &ty, self.names.line(&c.docs))
                        })
                        .collect(),
                ),
                // `use` of another interface's type.
                TypeDefKind::Type(_) => continue,
                other => panic!("a type this page can't show yet: {other:?}"),
            };
            writeln!(
                self.out,
                "\n#### {kind} `{}::{}`\n",
                snake(here),
                camel(name)
            )
            .unwrap();
            let docs = self.names.docs(&def.docs);
            if !docs.is_empty() {
                writeln!(self.out, "{docs}\n").unwrap();
            }
            if kind == "enum" && rows.iter().all(|(_, docs)| docs.is_empty()) {
                let all: Vec<_> = rows.iter().map(|(c, _)| format!("`{c}`")).collect();
                writeln!(self.out, "{}", all.join(", ")).unwrap();
                continue;
            }
            let head = if kind == "struct" { "Field" } else { "Case" };
            writeln!(self.out, "| {head} | |\n|---|---|").unwrap();
            for (code, docs) in rows {
                writeln!(self.out, "| `{code}` | {} |", docs.replace('|', "\\|")).unwrap();
            }
        }
    }

    /// Every event with its method, and when it comes.
    fn events(&mut self) {
        let events = self.find("events").clone();
        let TypeDefKind::Variant(all) = &self.resolve.types[events.types["event"]].kind else {
            panic!("event isn't a variant");
        };
        self.out.push_str(
            "\n## Events\n\nMethods of the `Plugin` trait. Each has an empty default, so write only the\nones you use. A type without a path is the one of the same name above.\n\n| Method | When |\n|---|---|\n",
        );
        for case in all.cases.clone() {
            let method = &self.names.events[&case.name];
            let method = &self.methods[method];
            // Written for Rust; the WIT's fits where there is none.
            let docs = if method.docs.is_empty() {
                self.names.line(&case.docs)
            } else {
                method.docs.replace("[`", "`").replace("`]", "`")
            };
            assert!(!docs.is_empty(), "{} has no documentation", case.name);
            writeln!(self.out, "| `{}` | {docs} |", method.signature).unwrap();
        }
    }
}

#[test]
fn the_api_reference_is_up_to_date() {
    let mut resolve = Resolve::default();
    resolve
        .push_dir(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("wit/v0.9"))
        .unwrap();
    let (methods, events) = methods(&read("crates/plugin/sdk/src/lib.rs"));
    let names = Names::new(&resolve, events);

    let listed: BTreeSet<&str> = SECTIONS.iter().flat_map(|(_, i)| *i).copied().collect();
    for (_, interface) in resolve.interfaces.iter() {
        let name = interface.name.as_deref().unwrap();
        assert!(
            listed.contains(name) || ["types", "events"].contains(&name),
            "add the interface {name} to SECTIONS"
        );
    }

    let mut page = Page {
        resolve: &resolve,
        names,
        methods,
        out: INTRO.to_string(),
    };
    page.out.push_str("\n| | |\n|---|---|\n");
    for (title, interfaces) in SECTIONS {
        let links: Vec<_> = interfaces
            .iter()
            .map(|i| format!("[`{i}`](#{i})"))
            .collect();
        writeln!(page.out, "| {title} | {} |", links.join(", ")).unwrap();
    }
    page.out.push_str(
        "| Also | [Events](#events), [shared types](#types), [the `Plugin` trait](#the-plugin-trait) |\n",
    );
    page.out.push_str(&read("docs/plugins/samples/trait.md"));
    for (title, interfaces) in SECTIONS {
        writeln!(page.out, "\n## {title}").unwrap();
        for interface in *interfaces {
            page.interface(interface, "###");
        }
    }
    page.interface("types", "##");
    page.events();

    let manifest = read("docs/plugins/manifest.md");
    for permission in Permission::ALL {
        let row = format!("| `{}` |", permission.as_str());
        assert!(manifest.contains(&row), "manifest.md has no row {row}");
    }

    let path = root().join("docs/plugins/api.md");
    if std::env::var_os("UPDATE_DOCS").is_some() {
        std::fs::write(&path, &page.out).unwrap();
        return;
    }
    assert!(
        read("docs/plugins/api.md") == page.out,
        "docs/plugins/api.md is out of date: run UPDATE_DOCS=1 cargo test -p hexa-plugin-runtime --test api_docs"
    );
}
