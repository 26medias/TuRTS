//! Compile the script files, and run `init` and `on_events` under the budgets (design 4, 8, 14.2).

use std::rc::Rc;
use std::sync::Arc;

use rune::runtime::{RuntimeContext, VmError};
use rune::{Context, Diagnostics, Source, Sources, Unit, Value, Vm};

use crate::data::Event;
use crate::error::{ScriptError, ScriptErrorKind};
use crate::game::{CallOutput, Ctx, Game};
use crate::host::GameHost;
use crate::limits::{Limits, MAX_EVENTS, MAX_FAULTS, MAX_SCRIPT_BYTES, MAX_SCRIPT_FILES};
use crate::plain::PlainValue;

/// One script file of the package: its path in the archive and its text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceFile {
    pub path: String,
    pub text: String,
}

fn context_error(error: impl std::fmt::Display) -> ScriptError {
    ScriptError::new(ScriptErrorKind::Host, format!("rune context: {error}"))
}

/// The Rune modules that a script can use: the MS core set
/// (`experiments/ms-scripting/ms_core/src/cand/rune.rs`), plus `mem`, `char`, `tuple`, the macros
/// and `test` (needed for `drop`, characters, tuples, `std::panic!`, `std::test::assert!`), plus the
/// module `game`. Left out on purpose: `std::collections` (`HashMap` and `HashSet` iterate in a
/// random order on each new map: a hidden input), `hash`, `any`, `bytes`, `future`, `stream`,
/// generators and `std::io` (no output). Rune has no module for files, time, network, process or
/// environment, so none of them is in the set. `tests/sandbox.rs` fails when one appears.
fn context() -> Result<Context, ScriptError> {
    use rune::modules as m;
    let build = || -> Result<Context, rune::ContextError> {
        let mut cx = Context::new();
        cx.install(m::iter::module()?)?;
        cx.install(m::core::module()?)?;
        cx.install(m::cmp::module()?)?;
        cx.install(m::clone::module()?)?;
        cx.install(m::num::module()?)?;
        cx.install(m::string::module()?)?;
        cx.install(m::f64::module()?)?;
        cx.install(m::fmt::module()?)?;
        cx.install(m::i64::module()?)?;
        cx.install(m::object::module()?)?;
        cx.install(m::ops::module()?)?;
        cx.install(m::option::module()?)?;
        cx.install(m::result::module()?)?;
        cx.install(m::vec::module()?)?;
        cx.install(m::slice::module()?)?;
        cx.install(m::mem::module()?)?;
        cx.install(m::char::module()?)?;
        cx.install(m::tuple::module()?)?;
        cx.install(m::macros::module()?)?;
        cx.install(m::macros::builtin::module()?)?;
        cx.install(m::test::module()?)?;
        cx.install(crate::game::module()?)?;
        Ok(cx)
    };
    build().map_err(context_error)
}

/// Rune gives its prelude (`Some`, `None`, `Ok`, `Err`, `Vec`, `String`, `drop`, the number
/// types) only to a context that has all default modules, and that context has the collections.
/// This line gives the same names to the files by `use` (the files share one root, so the first
/// file is enough). It has no line break, so the line
/// numbers of the script do not change. A macro cannot be imported: write `std::panic!`,
/// `std::fmt::format!` and `std::test::assert!` in full.
const PRELUDE: &str = "use std::option::Option; use std::option::Option::{Some, None}; use std::result::Result; use std::result::Result::{Ok, Err}; use std::vec::Vec; use std::string::String; use std::f64; use std::i64; use std::mem::drop; ";

/// A source loader that refuses every `mod name;`: a script never reads a file (design 4).
struct NoFiles;

impl rune::compile::SourceLoader for NoFiles {
    fn load(
        &mut self,
        _root: &std::path::Path,
        _item: &rune::Item,
        span: &dyn rune::ast::Spanned,
    ) -> rune::compile::Result<Source> {
        Err(rune::compile::Error::msg(
            span,
            "a script cannot load a file module",
        ))
    }
}

/// The script, compiled.
struct Compiled {
    unit: Arc<Unit>,
    runtime: Arc<RuntimeContext>,
    sources: Sources,
    /// The text of each source, in the order of the files (the first one has the prelude).
    texts: Vec<String>,
}

fn line_of(sources: &Sources, id: rune::SourceId, offset: usize) -> (Option<String>, Option<u32>) {
    match sources.get(id) {
        Some(source) => {
            let (line, _) = source.pos_to_utf8_linecol(offset);
            (Some(source.name().to_string()), Some(line as u32 + 1))
        }
        None => (None, None),
    }
}

fn compile(files: &[SourceFile]) -> Result<Compiled, ScriptError> {
    if files.len() > MAX_SCRIPT_FILES {
        return Err(ScriptError::new(
            ScriptErrorKind::Host,
            format!(
                "{} script files; the limit is {MAX_SCRIPT_FILES}",
                files.len()
            ),
        ));
    }
    let bytes: usize = files.iter().map(|file| file.text.len()).sum();
    if bytes > MAX_SCRIPT_BYTES {
        return Err(ScriptError::new(
            ScriptErrorKind::Host,
            format!("{bytes} bytes of script source; the limit is {MAX_SCRIPT_BYTES}"),
        ));
    }
    let cx = context()?;
    let runtime = Arc::new(cx.runtime().map_err(context_error)?);
    let mut sources = Sources::new();
    let mut texts = Vec::with_capacity(files.len());
    for (index, file) in files.iter().enumerate() {
        // All files share one root, so one file gives the imports to all.
        let text = if index == 0 {
            format!("{PRELUDE}{}", file.text)
        } else {
            file.text.clone()
        };
        let source = Source::new(&file.path, &text).map_err(context_error)?;
        sources.insert(source).map_err(context_error)?;
        texts.push(text);
    }
    let mut diagnostics = Diagnostics::new();
    let mut loader = NoFiles;
    let built = rune::prepare(&mut sources)
        .with_context(&cx)
        .with_diagnostics(&mut diagnostics)
        .with_source_loader(&mut loader)
        .build();
    match built {
        Ok(unit) => Ok(Compiled {
            unit: Arc::new(unit),
            runtime,
            sources,
            texts,
        }),
        Err(_) => Err(first_fatal(&diagnostics, &sources, &texts)),
    }
}

/// The first fatal diagnostic as a `ScriptError` with file and line.
fn first_fatal(diagnostics: &Diagnostics, sources: &Sources, texts: &[String]) -> ScriptError {
    use rune::ast::Spanned;
    use rune::compile::LinkerError;
    use rune::diagnostics::{Diagnostic, FatalDiagnosticKind};
    for diagnostic in diagnostics.diagnostics() {
        let Diagnostic::Fatal(fatal) = diagnostic else {
            continue;
        };
        let id = fatal.source_id();
        match fatal.kind() {
            FatalDiagnosticKind::CompileError(error) => {
                let (file, line) = line_of(sources, id, error.span().start.into_usize());
                return ScriptError::new(ScriptErrorKind::Syntax, error.to_string()).at(file, line);
            }
            FatalDiagnosticKind::LinkError(LinkerError::MissingFunction { spans, .. }) => {
                // The hash says nothing to a modder: name the function from the text of the call.
                if let Some((span, source_id)) = spans.first() {
                    // The sources are inserted in the order of `files`, so the id is the index.
                    let name = texts
                        .get(source_id.into_index())
                        .and_then(|text| text.get(span.range()))
                        .unwrap_or("?");
                    let (file, line) = line_of(sources, *source_id, span.start.into_usize());
                    return ScriptError::new(
                        ScriptErrorKind::Syntax,
                        format!("the script calls `{name}`, which does not exist"),
                    )
                    .at(file, line);
                }
                return ScriptError::new(ScriptErrorKind::Syntax, fatal.to_string());
            }
            other => {
                let (file, _) = line_of(sources, id, 0);
                return ScriptError::new(ScriptErrorKind::Syntax, other.to_string()).at(file, None);
            }
        }
    }
    ScriptError::new(ScriptErrorKind::Syntax, "the script did not compile")
}

/// Check that `init(game)` and `on_events(state, game, events)` exist with these arguments.
fn check_entry_points(vm: &mut Vm) -> Result<(), ScriptError> {
    let missing = |name: &str, params: &str| {
        ScriptError::new(
            ScriptErrorKind::Missing,
            format!("the script has no `pub fn {name}({params})`"),
        )
    };
    let init = vm.execute(["init"], (0i64,)).map(drop);
    vm.clear();
    init.map_err(|_| missing("init", "game"))?;
    let on_events = vm.execute(["on_events"], (0i64, 0i64, 0i64)).map(drop);
    vm.clear();
    on_events.map_err(|_| missing("on_events", "state, game, events"))
}

/// Compile the files and check the entry points. This is the check of `turts-pack`: it needs no
/// host and runs nothing. The error has the file and the line.
pub fn check_sources(files: &[SourceFile]) -> Result<(), ScriptError> {
    let compiled = compile(files)?;
    let mut vm = Vm::new(compiled.runtime.clone(), compiled.unit.clone());
    check_entry_points(&mut vm)
}

/// The script of one match: one `Vm`, one state value (design S2).
pub struct ScriptRuntime {
    vm: Vm,
    sources: Sources,
    texts: Vec<String>,
    ctx: Rc<Ctx>,
    game: Value,
    limits: Limits,
    seed: u64,
    state: Option<PlainValue>,
    faults: u32,
}

impl ScriptRuntime {
    /// Compile the files. It does not call `init`. A compile error or a missing entry point is the
    /// error of the boot (design 8).
    pub fn new(files: &[SourceFile], seed: u64, limits: Limits) -> Result<Self, ScriptError> {
        let compiled = compile(files)?;
        let mut vm = Vm::new(compiled.runtime.clone(), compiled.unit.clone());
        check_entry_points(&mut vm)?;
        let ctx = Ctx::new(seed);
        let game = Value::new(Game { ctx: ctx.clone() }).map_err(context_error)?;
        Ok(ScriptRuntime {
            vm,
            sources: compiled.sources,
            texts: compiled.texts,
            ctx,
            game,
            limits,
            seed,
            state: None,
            faults: 0,
        })
    }

    /// The match seed that the random source started from.
    pub fn seed(&self) -> u64 {
        self.seed
    }

    /// The state after the last good call; `None` before `init`.
    pub fn state(&self) -> Option<&PlainValue> {
        self.state.as_ref()
    }

    /// How many calls have faulted.
    pub fn faults(&self) -> u32 {
        self.faults
    }

    /// True after 3 faults: every later call is refused (design 8).
    pub fn is_disabled(&self) -> bool {
        self.faults >= MAX_FAULTS
    }

    /// Call `init(game)`. On an error the runtime has no state and the match must not start.
    pub fn init(&mut self, host: &dyn GameHost) -> Result<CallOutput, ScriptError> {
        if self.state.is_some() {
            return Err(ScriptError::new(ScriptErrorKind::Host, "init ran before"));
        }
        let (output, state) = self.call("init", host, &[])?;
        self.state = Some(state);
        Ok(output)
    }

    /// Call `on_events(state, game, events)`. At most 1,024 events (design 5); the host keeps the
    /// rest for the next tick. On a fault the operations are dropped, the state stays as it was,
    /// and the fault is counted (design 14.2).
    pub fn on_events(
        &mut self,
        host: &dyn GameHost,
        events: &[Event],
    ) -> Result<CallOutput, ScriptError> {
        if self.is_disabled() {
            return Err(ScriptError::new(
                ScriptErrorKind::Disabled,
                format!("the script is off after {MAX_FAULTS} faults"),
            ));
        }
        if events.len() > MAX_EVENTS {
            return Err(ScriptError::new(
                ScriptErrorKind::Host,
                format!(
                    "{} events in one call; the limit is {MAX_EVENTS}",
                    events.len()
                ),
            ));
        }
        if self.state.is_none() {
            return Err(ScriptError::new(
                ScriptErrorKind::Host,
                "on_events ran before init",
            ));
        }
        let (output, state) = self.call("on_events", host, events)?;
        self.state = Some(state);
        Ok(output)
    }

    /// The arguments of a call, built outside the memory limit.
    fn arguments(
        &self,
        name: &str,
        events: &[Event],
    ) -> Result<Vec<Value>, rune::runtime::RuntimeError> {
        if name == "init" {
            return Ok(vec![self.game.clone()]);
        }
        let state = match &self.state {
            Some(state) => state.to_rune()?,
            None => Value::empty(),
        };
        let mut list = rune::alloc::Vec::try_with_capacity(events.len())?;
        for event in events {
            list.try_push(event.to_value()?)?;
        }
        Ok(vec![state, self.game.clone(), Value::vec(list)?])
    }

    /// One call under the budgets. A fault drops the operations, keeps the state and the random
    /// source as they were, and is counted.
    fn call(
        &mut self,
        name: &'static str,
        host: &dyn GameHost,
        events: &[Event],
    ) -> Result<(CallOutput, PlainValue), ScriptError> {
        let args = self
            .arguments(name, events)
            .map_err(|e| ScriptError::new(ScriptErrorKind::Host, e.to_string()))?;
        let rng_before = self.ctx.state.borrow().rng.clone();
        self.ctx.begin();
        let instructions = self
            .limits
            .instructions(events.len())
            .min(usize::MAX as u64 - 1) as usize;
        let returned = {
            let _scope = self.ctx.enter(host);
            let vm = &mut self.vm;
            // `execute` and not `call`: `call` resets the instruction pointer before it returns, and a
            // stop of the budget has no other place in its error.
            rune::alloc::limit::with(
                self.limits.memory,
                rune::runtime::budget::with(instructions, || match vm.execute([name], args) {
                    Ok(mut execution) => execution.complete().into_result(),
                    Err(error) => Err(error),
                }),
            )
            .call()
        };
        let last_ip = self.vm.last_ip();
        self.vm.clear();
        let outcome = match returned {
            Err(error) => Err(self.vm_error(error, instructions, last_ip)),
            Ok(value) => PlainValue::from_rune(&value).map_err(|error| {
                ScriptError::new(
                    ScriptErrorKind::State,
                    format!("the state that `{name}` returned is not valid at {error}"),
                )
            }),
        };
        match outcome {
            Ok(state) => {
                let mut call_state = self.ctx.state.borrow_mut();
                let output = CallOutput {
                    operations: std::mem::take(&mut call_state.operations),
                    refused: std::mem::take(&mut call_state.refused),
                };
                Ok((output, state))
            }
            Err(error) => {
                let mut call_state = self.ctx.state.borrow_mut();
                call_state.operations.clear();
                call_state.refused.clear();
                call_state.rng = rng_before;
                self.faults += 1;
                Err(error)
            }
        }
    }

    /// Map a Rune error to a kind, with the file and the line of the instruction that failed.
    fn vm_error(&self, error: VmError, instructions: usize, last_ip: usize) -> ScriptError {
        let text = error.to_string();
        let kind = classify(&text);
        let debug = self.vm.unit().debug_info();
        // The compiler adds instructions with no source place (the jump of a loop): go back to the
        // nearest one that has a place.
        // It must stay in the same function: an empty `loop { }` has no place of its own.
        let located = |ip: usize| {
            let debug = debug?;
            let function = debug.function_at(ip).map(|(hash, _)| hash);
            (0..=ip.min(1 << 20))
                .rev()
                .take_while(|ip| debug.function_at(*ip).map(|(hash, _)| hash) == function)
                .find_map(|ip| {
                    debug.instruction_at(ip).map(|instruction| {
                        line_of(
                            &self.sources,
                            instruction.source_id,
                            instruction.span.start.into_usize(),
                        )
                    })
                })
        };
        // A stop of the budget has no location in the error: the last instruction that ran is the one.
        let found = error
            .first_location()
            .and_then(|location| located(location.ip))
            .or_else(|| located(last_ip))
            .filter(|(file, _)| file.is_some());
        // A function with no instruction that has a place (a bare `loop { }`, or a recursion)
        // gives the place of the function: its file and the line of its `fn`, never null.
        let (file, line, function) = match found {
            Some((file, line)) => (file, line, None),
            None => {
                let (name, file, line) = self.function_place(last_ip);
                (file, line, name)
            }
        };
        let in_function = function
            .map(|name| format!(" (in the function `{name}`)"))
            .unwrap_or_default();
        let message = match kind {
            ScriptErrorKind::Budget => format!(
                "the call used all of its {instructions} instructions (the budget is {} plus {} for each event); look for a loop that does not end{in_function}",
                self.limits.instructions_base, self.limits.instructions_per_event
            ),
            ScriptErrorKind::Memory => format!(
                "the call needed more than its {} bytes of memory ({text}){in_function}",
                self.limits.memory
            ),
            _ if text.contains("Missing instance function") && text.contains("::game::Game") => {
                format!(
                    "the game value has no method with that name; the methods are: {}",
                    crate::game::METHODS.join(", ")
                )
            }
            _ => format!("{text}{in_function}"),
        };
        ScriptError::new(kind, message).at(file, line)
    }

    /// The source files, in the order of the package files.
    fn each_source(&self) -> impl Iterator<Item = &rune::Source> {
        (0..).map_while(|index| {
            rune::SourceId::try_from(index)
                .ok()
                .and_then(|id| self.sources.get(id))
        })
    }

    /// The best place that the script text gives for the function that ran at `ip`: its name,
    /// the file, and the line of its `fn`. The file is always the first file at least.
    fn function_place(&self, ip: usize) -> (Option<String>, Option<String>, Option<u32>) {
        let name = self
            .vm
            .unit()
            .debug_info()
            .and_then(|debug| debug.function_at(ip))
            .and_then(|(_, signature)| {
                signature
                    .path
                    .to_string()
                    .rsplit("::")
                    .next()
                    .map(str::to_owned)
            })
            .filter(|name| !name.is_empty());
        if let Some(name) = &name {
            for (source, text) in self.each_source().zip(&self.texts) {
                let needle = format!("fn {name}");
                let hit = text.lines().position(|text| {
                    text.find(&needle)
                        .is_some_and(|at| text[at + needle.len()..].trim_start().starts_with('('))
                });
                if let Some(line) = hit {
                    return (
                        Some(name.clone()),
                        Some(source.name().to_string()),
                        Some(line as u32 + 1),
                    );
                }
            }
        }
        let file = self
            .each_source()
            .next()
            .map(|source| source.name().to_string());
        (name, file, None)
    }
}

/// The kind of a Rune error from its text. The tests in `tests/budgets.rs` fail when Rune changes
/// the text of a budget or memory stop.
fn classify(text: &str) -> ScriptErrorKind {
    let lower = text.to_lowercase();
    // A panic or an unwrap of an Err carries the text of the script (for example "over_budget"):
    // it is a runtime error, whatever words it holds.
    if lower.contains("panicked") || lower.contains("unwrap") {
        ScriptErrorKind::Runtime
    } else if lower.contains("limited") {
        ScriptErrorKind::Budget
    } else if lower.contains("alloc") || lower.contains("memory") {
        ScriptErrorKind::Memory
    } else {
        ScriptErrorKind::Runtime
    }
}
