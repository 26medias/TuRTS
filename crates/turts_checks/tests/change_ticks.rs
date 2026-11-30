//! The change-tick guard of the audit (`crates/turts_sim/src/economy/world_mark.rs`).
//!
//! The audit builds a new state of the world only when the world was written, and it learns that from the change
//! ticks of Bevy (`WorldMark::unchanged`). A write that leaves no change tick is not seen: the audit reuses a state
//! that is stale. Nothing in `turts_sim` writes that way today. This scan keeps it so. It refuses, in the production
//! code of `crates/turts_sim/src`:
//!
//! 1. `SparseSet` storage (the question reads the columns of the tables only): the name `SparseSet`, also in an
//!    attribute (`#[component(storage = "SparseSet")]`);
//! 2. `bypass_change_detection` (a write behind the change tick);
//! 3. `NonSend`, `NonSendMut`, `NonSendMarker` and the non-send resource calls (not in a table);
//! 4. a field of interior mutability (a `Cell` of std, `RefCell`, `UnsafeCell`, `OnceCell`, `OnceLock`, `Mutex`,
//!    `RwLock`, an `Atomic*`) in a type that derives or implements `Component` or `Resource`, also through a type of
//!    the crate that holds one (a write through a cell leaves no change tick).
//!
//! A true exception goes in `ALLOWED` with its reason; the test of the list requires that each entry still matches.
//! The scan reads names, not types: it does not see a write that a macro hides, an alias of a type, or a write through a
//! raw pointer. THE RUN-TIME CHECK FOR WHAT IT CANNOT SEE is `TURTS_AUDIT_VERIFY_REUSE=1` (the engine_audit tests
//! of `turts_server`; the spec section 12.2): without it a write with no change tick is not seen.
//!
//! Each pattern has a fixture that must be red: a scan that finds nothing in a fixture is a failure.

mod support;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use syn::visit::Visit;

/// (file, the thing found, the reason). A guard with no exception is better; each one is a risk for the audit.
const ALLOWED: &[(&str, &str, &str)] = &[
    (
        "crates/turts_sim/src/terrain/ground_cache.rs",
        "Resource `GroundSupportCache` holds interior mutability",
        "a cache of the read-only phase capture (its doc comment): a miss is exact and no simulation answer or audit state reads it",
    ),
    (
        "crates/turts_sim/src/economy/faults.rs",
        "the name `bypass_change_detection`",
        "the engine fault `unstamped_write` (feature `test-probes`) is the permanent red proof of `TURTS_AUDIT_VERIFY_REUSE`",
    ),
];

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Names of the ways around the change tick.
const NAMES: &[&str] = &[
    "SparseSet",
    "bypass_change_detection",
    "NonSend",
    "NonSendMut",
    "NonSendMarker",
    "insert_non_send_resource",
    "init_non_send_resource",
    "non_send_resource",
    "non_send_resource_mut",
    "get_non_send_resource",
    "get_non_send_resource_mut",
    "remove_non_send_resource",
];

/// Types of interior mutability by their last name. `Cell` is special: the grid cell of the terrain has that name.
const CELLS: &[&str] = &[
    "RefCell",
    "UnsafeCell",
    "OnceCell",
    "OnceLock",
    "Mutex",
    "RwLock",
    "AtomicBool",
    "AtomicI8",
    "AtomicI16",
    "AtomicI32",
    "AtomicI64",
    "AtomicIsize",
    "AtomicU8",
    "AtomicU16",
    "AtomicU32",
    "AtomicU64",
    "AtomicUsize",
    "AtomicPtr",
];

fn item_attrs(item: &syn::Item) -> &[syn::Attribute] {
    match item {
        syn::Item::Fn(x) => &x.attrs,
        syn::Item::Mod(x) => &x.attrs,
        syn::Item::Impl(x) => &x.attrs,
        syn::Item::Struct(x) => &x.attrs,
        syn::Item::Enum(x) => &x.attrs,
        syn::Item::Const(x) => &x.attrs,
        syn::Item::Static(x) => &x.attrs,
        syn::Item::Trait(x) => &x.attrs,
        syn::Item::Use(x) => &x.attrs,
        syn::Item::Type(x) => &x.attrs,
        _ => &[],
    }
}

/// A type of the crate (a struct or an enum): the types in its fields, and whether it is a Component or a Resource.
#[derive(Default)]
struct Def {
    fields: Vec<syn::Type>,
    /// "Component" or "Resource" when the type derives or implements it.
    kind: Option<&'static str>,
    file: String,
    /// The file of the type imports the `Cell` of std.
    std_cell: bool,
}

#[derive(Default)]
struct Scan {
    file: String,
    hits: Vec<(String, String)>,
    defs: BTreeMap<String, Def>,
    /// The file imports the `Cell` of std (a bare `Cell` is then the cell, not a grid cell).
    std_cell: bool,
}

impl Scan {
    fn hit(&mut self, what: String) {
        self.hits.push((self.file.clone(), what));
    }
}

/// "Component" or "Resource" when the attributes derive it.
fn derived_kind(attrs: &[syn::Attribute]) -> Option<&'static str> {
    attrs.iter().find_map(|attr| {
        if !attr.path().is_ident("derive") {
            return None;
        }
        let syn::Meta::List(list) = &attr.meta else {
            return None;
        };
        let text = list.tokens.to_string();
        let mut words = text.split(|c: char| !c.is_alphanumeric() && c != '_');
        words.find_map(|word| match word {
            "Component" => Some("Component"),
            "Resource" => Some("Resource"),
            _ => None,
        })
    })
}

/// The names in a `use` tree.
fn use_names(tree: &syn::UseTree, names: &mut Vec<String>) {
    match tree {
        syn::UseTree::Path(path) => {
            names.push(path.ident.to_string());
            use_names(&path.tree, names);
        }
        syn::UseTree::Name(name) => names.push(name.ident.to_string()),
        syn::UseTree::Rename(rename) => names.push(rename.ident.to_string()),
        syn::UseTree::Glob(_) => {}
        syn::UseTree::Group(group) => group.items.iter().for_each(|item| use_names(item, names)),
    }
}

impl<'ast> Visit<'ast> for Scan {
    fn visit_item(&mut self, item: &'ast syn::Item) {
        if !support::production_attrs(item_attrs(item)) {
            return;
        }
        match item {
            syn::Item::Struct(item) => {
                // A field for tests only (`#[cfg(test)]`) is not in the engine.
                let fields: Vec<syn::Type> = item
                    .fields
                    .iter()
                    .filter(|field| support::production_attrs(&field.attrs))
                    .map(|field| field.ty.clone())
                    .collect();
                let entry = self.defs.entry(item.ident.to_string()).or_default();
                entry.fields.extend(fields);
                entry.kind = entry.kind.or(derived_kind(&item.attrs));
                entry.file = self.file.clone();
                entry.std_cell = self.std_cell;
            }
            syn::Item::Enum(item) => {
                let fields: Vec<syn::Type> = item
                    .variants
                    .iter()
                    .flat_map(|variant| {
                        variant
                            .fields
                            .iter()
                            .filter(|field| support::production_attrs(&field.attrs))
                            .map(|field| field.ty.clone())
                    })
                    .collect();
                let entry = self.defs.entry(item.ident.to_string()).or_default();
                entry.fields.extend(fields);
                entry.kind = entry.kind.or(derived_kind(&item.attrs));
                entry.file = self.file.clone();
                entry.std_cell = self.std_cell;
            }
            syn::Item::Impl(item) => {
                if let (Some((_, path, _)), syn::Type::Path(target)) =
                    (&item.trait_, &*item.self_ty)
                    && let Some(kind) =
                        match path.segments.last().map(|s| s.ident.to_string()).as_deref() {
                            Some("Component") => Some("Component"),
                            Some("Resource") => Some("Resource"),
                            _ => None,
                        }
                    && let Some(segment) = target.path.segments.last()
                {
                    let entry = self.defs.entry(segment.ident.to_string()).or_default();
                    entry.kind = entry.kind.or(Some(kind));
                    entry.file = self.file.clone();
                    entry.std_cell |= self.std_cell;
                }
            }
            syn::Item::Use(item) => {
                let mut names = Vec::new();
                use_names(&item.tree, &mut names);
                if names.iter().any(|n| n == "cell") && names.iter().any(|n| n == "Cell") {
                    self.std_cell = true;
                }
            }
            _ => {}
        }
        syn::visit::visit_item(self, item);
    }
    fn visit_attribute(&mut self, attr: &'ast syn::Attribute) {
        let text = match &attr.meta {
            syn::Meta::List(list) => list.tokens.to_string(),
            syn::Meta::NameValue(value) => match &value.value {
                syn::Expr::Lit(lit) => match &lit.lit {
                    syn::Lit::Str(text) => text.value(),
                    _ => String::new(),
                },
                _ => String::new(),
            },
            syn::Meta::Path(_) => String::new(),
        };
        if text.contains("SparseSet") {
            self.hit("the name `SparseSet` in an attribute".into());
        }
        syn::visit::visit_attribute(self, attr);
    }
    fn visit_path_segment(&mut self, segment: &'ast syn::PathSegment) {
        let name = segment.ident.to_string();
        if NAMES.contains(&name.as_str()) {
            self.hit(format!("the name `{name}`"));
        }
        syn::visit::visit_path_segment(self, segment);
    }
    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        let name = call.method.to_string();
        if NAMES.contains(&name.as_str()) {
            self.hit(format!("the name `{name}`"));
        }
        syn::visit::visit_expr_method_call(self, call);
    }
}

/// Does the type name a cell? `names` are the types of the crate that hold one.
fn mentions_cell(ty: &syn::Type, names: &BTreeSet<String>, std_cell: bool) -> bool {
    match ty {
        syn::Type::Path(path) => {
            let segments: Vec<String> = path
                .path
                .segments
                .iter()
                .map(|s| s.ident.to_string())
                .collect();
            let last = segments.last().cloned().unwrap_or_default();
            let named = CELLS.contains(&last.as_str())
                || names.contains(&last)
                || (last == "Cell" && (std_cell || segments.iter().any(|s| s == "cell")));
            named
                || path.path.segments.iter().any(|segment| match &segment.arguments {
                    syn::PathArguments::AngleBracketed(args) => args.args.iter().any(|arg| {
                        matches!(arg, syn::GenericArgument::Type(inner) if mentions_cell(inner, names, std_cell))
                    }),
                    _ => false,
                })
        }
        syn::Type::Reference(reference) => mentions_cell(&reference.elem, names, std_cell),
        syn::Type::Tuple(tuple) => tuple
            .elems
            .iter()
            .any(|t| mentions_cell(t, names, std_cell)),
        syn::Type::Array(array) => mentions_cell(&array.elem, names, std_cell),
        syn::Type::Slice(slice) => mentions_cell(&slice.elem, names, std_cell),
        syn::Type::Paren(paren) => mentions_cell(&paren.elem, names, std_cell),
        syn::Type::Group(group) => mentions_cell(&group.elem, names, std_cell),
        _ => false,
    }
}

/// The hits in some sources: (file, source text).
fn scan(sources: &[(&str, &str)]) -> Vec<(String, String)> {
    let mut all = Scan::default();
    for (file, text) in sources {
        let parsed = syn::parse_file(text).expect("the source parses");
        if !support::production_attrs(&parsed.attrs) {
            continue;
        }
        all.file = (*file).to_string();
        all.std_cell = false;
        all.visit_file(&parsed);
    }
    // The types that hold a cell, by name, to the end of the chain of fields.
    let mut holders: BTreeSet<String> = BTreeSet::new();
    loop {
        let before = holders.len();
        for (name, def) in &all.defs {
            if def
                .fields
                .iter()
                .any(|ty| mentions_cell(ty, &holders, def.std_cell))
            {
                holders.insert(name.clone());
            }
        }
        if holders.len() == before {
            break;
        }
    }
    let mut hits = all.hits;
    for (name, def) in &all.defs {
        if let Some(kind) = def.kind
            && holders.contains(name)
        {
            hits.push((
                def.file.clone(),
                format!("{kind} `{name}` holds interior mutability"),
            ));
        }
    }
    hits.sort();
    hits.dedup();
    hits
}

fn sources() -> Vec<(String, String)> {
    let root = repo().canonicalize().expect("repo root");
    let files =
        support::production_sources(&[root.join("crates/turts_sim/src")]).expect("sources read");
    files
        .iter()
        .map(|path: &PathBuf| {
            let name = path
                .canonicalize()
                .unwrap()
                .strip_prefix(&root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            (name, std::fs::read_to_string(path).expect("read"))
        })
        .collect()
}

fn allowed(hit: &(String, String)) -> bool {
    ALLOWED
        .iter()
        .any(|(file, what, _)| *file == hit.0 && hit.1 == *what)
}

#[test]
fn turts_sim_has_no_write_that_leaves_no_change_tick() {
    let list = sources();
    assert!(
        list.len() > 50,
        "the scan must read the sim sources: it read {}",
        list.len()
    );
    let refs: Vec<(&str, &str)> = list.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let found: Vec<String> = scan(&refs)
        .into_iter()
        .filter(|hit| !allowed(hit))
        .map(|(file, what)| format!("{file}: {what}"))
        .collect();
    assert!(
        found.is_empty(),
        "a way around the change tick (the audit would reuse a stale state; see the header of this test, and \
         `TURTS_AUDIT_VERIFY_REUSE`):\n{}",
        found.join("\n")
    );
}

/// An entry of the list that no longer matches is a leftover: it would hide a later defect in the same file.
#[test]
fn each_allowed_exception_still_matches_something() {
    let list = sources();
    let refs: Vec<(&str, &str)> = list.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let hits = scan(&refs);
    for (file, what, reason) in ALLOWED {
        assert!(!reason.is_empty(), "{file}: an exception needs a reason");
        assert!(
            hits.iter().any(|hit| hit.0 == *file && hit.1 == *what),
            "the exception {file}: {what} matches nothing: remove it"
        );
    }
}

fn found(source: &str) -> Vec<String> {
    scan(&[("fixture.rs", source)])
        .into_iter()
        .map(|(_, what)| what)
        .collect()
}

/// Each way around the change tick has a fixture that the scan must find. Red when the scan cannot see one.
#[test]
fn every_pattern_has_a_fixture_that_the_scan_finds() {
    let fixtures: [(&str, &str); 12] = [
        (
            "a sparse set in an attribute",
            "#[derive(Component)] #[component(storage = \"SparseSet\")] struct A(u32);",
        ),
        (
            "the sparse set storage type",
            "fn f() -> StorageType { StorageType::SparseSet }",
        ),
        (
            "bypass_change_detection",
            "fn f(world: &mut World) { world.resource_mut::<R>().bypass_change_detection().0 += 1; }",
        ),
        (
            "NonSend as a parameter",
            "fn f(x: NonSend<Window>) { let _ = x; }",
        ),
        (
            "NonSendMut as a parameter",
            "fn f(x: NonSendMut<Window>) { let _ = x; }",
        ),
        (
            "a non-send resource call",
            "fn f(world: &mut World) { world.insert_non_send_resource(1u32); }",
        ),
        (
            "a Mutex in a Resource",
            "use std::sync::Mutex; #[derive(Resource)] struct R(Mutex<u32>);",
        ),
        (
            "an atomic in a Component",
            "#[derive(Component)] struct C { n: std::sync::atomic::AtomicUsize }",
        ),
        (
            "the std Cell in a Resource",
            "use std::cell::Cell; #[derive(Resource)] struct R { c: Cell<u32> }",
        ),
        (
            "a RefCell in a Resource by the path of std",
            "#[derive(Resource)] struct R { c: std::cell::RefCell<Vec<u8>> }",
        ),
        (
            "a cell in a type that a Resource holds",
            "struct Cache { n: std::sync::atomic::AtomicU32 } #[derive(Resource)] struct R { cache: Vec<Cache> }",
        ),
        (
            "an impl of Resource for a type with a cell",
            "struct R { m: std::sync::Mutex<u8> } impl Resource for R {}",
        ),
    ];
    for (name, source) in fixtures {
        assert!(
            !found(source).is_empty(),
            "the scan must find `{name}`: {source}"
        );
    }
}

/// What the scan must leave alone: the grid cell of the terrain, a cell in a type that is no Component or Resource,
/// and code that is only for tests.
#[test]
fn clean_code_gives_no_hit() {
    let clean = [
        "#[derive(Resource)] struct R { grid: Vec<Cell>, v: Vec<u32> } struct Cell { x: u32 }",
        "use turts_rules::terrain::geometry::Cell; #[derive(Component)] struct C { at: Cell }",
        "struct Probe { m: std::sync::Mutex<u8> } fn f(p: &Probe) { let _ = p; }",
        "#[cfg(test)] mod tests { #[derive(Resource)] struct R(std::sync::Mutex<u8>); fn f(w: &mut World) { w.x().bypass_change_detection(); } }",
        "#[derive(Resource)] struct R { n: std::sync::Arc<Vec<u8>> }",
        "#[derive(Resource)] struct R { n: u8, #[cfg(test)] probe: std::sync::atomic::AtomicUsize }",
    ];
    for source in clean {
        assert_eq!(found(source), Vec::<String>::new(), "{source}");
    }
}

#[test]
fn the_scan_roots_exist() {
    let root: &Path = &repo();
    assert!(
        root.join("crates/turts_sim/src/economy/world_mark.rs")
            .is_file()
    );
}
