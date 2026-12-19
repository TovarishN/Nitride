//! Parses as JSON, for tools that compare trees. Enabled by the `observe`
//! feature.
use nitride_codegen::LoadedLanguage;
use nitride_core::natives::Natives;
use nitride_core::*;
use nitride_prepare::ProjectReader;
use serde_json::{Value, json};
use std::path::Path;

/// The strict parse of each source in the project's language, which is
/// prepared once with the host functions of `natives`. `reader` reads the
/// project; the sources come from disk.
pub fn parse_project_in(
    project: &Path,
    sources: &[String],
    reader: &dyn ProjectReader,
    natives: &Natives,
) -> Result<Vec<Value>, String> {
    let loaded = load(project, reader, natives)?;
    observe(sources, |text| syntax_observe(loaded.language(), text))
}

/// Strict syntax projection for a host compiler, using the saved grammar.
pub fn project_tokens_in(
    project: &Path,
    sources: &[String],
    reader: &dyn ProjectReader,
    natives: &Natives,
) -> Result<Vec<Value>, String> {
    let prepared =
        nitride_prepare::prepare_project_in(project, reader, natives).map_err(|e| e.to_string())?;
    if !nitride_prepare::projection::has_rewrites(&prepared.data) {
        return observe(sources, |_| json!({"ok":true,"nodes":[]}));
    }
    let loaded = LoadedLanguage::load_in(&prepared.data.to_string(), natives)?;
    let language = loaded.language();
    observe(sources, |text| {
        match parse(language, text, Limits::default()) {
            Ok(tree) => {
                match nitride_prepare::projection::source_edits(&prepared.data, language, &tree) {
                    Ok(nodes) => json!({"ok":true,"nodes":nodes}),
                    Err(error) => json!({"ok":false,"error":error,"span":[0,text.len()]}),
                }
            }
            Err(error) => json!({"ok":false,"error":error.category,"span":error.span}),
        }
    })
}

/// [`parse_project_in`], recovering from errors.
pub fn recover_project_in(
    project: &Path,
    sources: &[String],
    reader: &dyn ProjectReader,
    natives: &Natives,
) -> Result<Vec<Value>, String> {
    // A recovered analysis borrows its language for the life of the process.
    let loaded: &'static LoadedLanguage = Box::leak(Box::new(load(project, reader, natives)?));
    observe(sources, |text| recovery_observe(loaded.language(), text))
}

fn load(
    project: &Path,
    reader: &dyn ProjectReader,
    natives: &Natives,
) -> Result<LoadedLanguage, String> {
    let prepared =
        nitride_prepare::prepare_project_in(project, reader, natives).map_err(|e| e.to_string())?;
    LoadedLanguage::load_in(&prepared.data.to_string(), natives)
}

/// Each source's observation, with its path.
fn observe(sources: &[String], observe: impl Fn(&str) -> Value) -> Result<Vec<Value>, String> {
    sources
        .iter()
        .map(|path| {
            let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
            let mut observation = observe(&text);
            observation["path"] = json!(path);
            Ok(observation)
        })
        .collect()
}

/// The strict parse of `source`: its nodes as Nitrogen reports them, or where
/// it failed.
pub fn syntax_observe(language: &Language<'_>, source: &str) -> Value {
    let tree = match parse(language, source, Limits::default()) {
        Ok(tree) => tree,
        Err(error) => {
            return json!({"ok":false,"error":error.category,"span":error.span,"semantic_validation":false});
        }
    };
    fn alias(expr: &Expr) -> bool {
        match expr {
            Expr::Ref(_) => true,
            Expr::Label(_, inner) => alias(inner),
            Expr::Choice(items) => !items.is_empty() && items.iter().all(alias),
            _ => false,
        }
    }
    let mut nodes = Vec::new();
    let mut stack = vec![(tree.root, None::<usize>)];
    while let Some((id, parent)) = stack.pop() {
        let node = tree.nodes[id as usize];
        let rule = &language.rules[node.rule as usize];
        // Nitrogen (EmitModel.IsAlias): a plain syntax rule of literals and
        // references, or a choice of them, has no node; neither does a
        // transparent alternative. Alternatives and tokens keep theirs.
        fn literals_and_references(expr: &Expr) -> bool {
            match expr {
                Expr::Ref(_) | Expr::Literal(_) => true,
                Expr::Choice(items) => items
                    .iter()
                    .all(|i| matches!(i, Expr::Ref(_) | Expr::Literal(_))),
                _ => false,
            }
        }
        let plain_alias =
            rule.owner.is_none() && !rule.lexical && literals_and_references(&rule.expr);
        // A syntax-only rule's own flag was decided before context tests were
        // folded away (a test is not a reference): a rule that tests context
        // keeps its node though its folded body is one reference.
        let decided = matches!(language.profile, Profile::SyntaxOnly)
            && !rule.lexical
            && node.rule != language.start;
        let hidden = if decided {
            rule.alias
        } else {
            alias(&rule.expr) || plain_alias
        };
        // Nitrogen's Ambiguous node is not a rule: its candidates are
        // children of the enclosing node, and a diagnostic reports it.
        let ambiguous = language.is_ambiguity(node.rule, node.child_count);
        let next_parent = if !hidden && !rule.transparent && !ambiguous {
            let index = nodes.len();
            nodes.push(json!({"rule":rule.name,"span":node.span,"parent":parent}));
            Some(index)
        } else {
            parent
        };
        // Tokens are leaves in Nitrogen: rules matched inside a token have no nodes.
        if rule.lexical {
            continue;
        }
        stack.extend(
            tree.children(id)
                .iter()
                .rev()
                .map(|edge| (edge.node, next_parent)),
        );
    }
    let ambiguities = tree.ambiguity_diagnostics();
    if ambiguities.is_empty() {
        return json!({"ok":true,"profile":"syntax-only","semantic_validation":false,"nodes":nodes});
    }
    let diagnostics: Vec<Value> = ambiguities
        .iter()
        .map(|d| json!({"category":d.category,"span":d.span,"message":d.message}))
        .collect();
    json!({"ok":true,"profile":"syntax-only","semantic_validation":false,"nodes":nodes,"diagnostics":diagnostics})
}
/// The recovering parse of `source`: nodes, repairs, coverage, diagnostics
/// and what analysis made of it. Nothing is executed.
pub fn recovery_observe(language: &'static Language<'static>, source: &str) -> Value {
    let start = std::time::Instant::now();
    let parsed = parse_recovering(
        language,
        source,
        Limits::default(),
        RecoveryOptions::default(),
    );
    let parse_ns = start.elapsed().as_nanos() as u64;
    let analysis = compile_recovering(language, &parsed, Limits::default());
    let tree = &parsed.tree;
    let diagnostics: Vec<_> = analysis
        .diagnostics
        .iter()
        .map(|d| json!({"category":d.category,"span":d.span,"message":d.message,"code":d.code}))
        .collect();
    let damaged: std::collections::HashSet<_> =
        tree.recovery().map_or_else(Default::default, |r| {
            r.damaged_nodes.iter().copied().collect()
        });
    let nodes: Vec<_> = tree.nodes.iter().enumerate().map(|(id,n)| {
        let rule = &language.rules[n.rule as usize];
        json!({"id":id,"rule":rule.name,"span":n.span,"lexical":rule.lexical,"missing":damaged.contains(&(id as u32)),"item":matches!(rule.action,Action::Declare { .. } | Action::Show { .. } | Action::Template { .. } | Action::Alias { .. }),"children":tree.children(id as u32).iter().map(|e|json!({"label":tree.label(e),"node":e.node})).collect::<Vec<_>>()})
    }).collect();
    let repairs: Vec<_> = tree.recovery().map(|r|r.repairs.iter().map(|repair| match repair {
        Repair::Missing {expected,at} => json!({"kind":"missing","at":at,"expected":match expected {Expected::Literal(text)=>text.to_string(),Expected::Rule(id)=>language.rules[*id as usize].name.into(),Expected::Character=>"character".into()}}),
        Repair::Skipped {span} => json!({"kind":"skipped","span":span}),
    }).collect()).unwrap_or_default();
    let coverage: Vec<_> = tree
        .recovery()
        .map(|r| {
            r.coverage
                .iter()
                .map(|c| json!({"span":c.span,"kind":format!("{:?}",c.kind)}))
                .collect()
        })
        .unwrap_or_else(|| {
            if source.is_empty() {
                vec![]
            } else {
                vec![json!({"span":[0,source.len()],"kind":"Retained"})]
            }
        });
    let mut hir = vec![];
    let mut bindings = vec![];
    let mut statements = vec![];
    if let Some(program) = &analysis.program {
        for (id, n) in program.nodes.iter().enumerate() {
            let mut value = match &n.kind {
                HirKind::Error => json!({"kind":"error"}),
                HirKind::Constant(value) => json!({"kind":"constant","value":value}),
                HirKind::Reference(symbol) => json!({"kind":"reference","symbol":symbol}),
                HirKind::Builtin(value) => {
                    json!({"kind":"builtin","name":value.name,"namespace":value.kind})
                }
                HirKind::Text { start, end } => {
                    json!({"kind":"text","value":&program.text[*start as usize..*end as usize]})
                }
                HirKind::Operation { operation, args } => {
                    json!({"kind":"operation","operation":language.operations[*operation as usize].id,"args":&program.args[args.start as usize..args.end as usize]})
                }
            };
            value["id"] = json!(id);
            value["span"] = json!(n.span);
            value["type"] = json!(n.ty);
            value["origins"] = json!(program.origins(id as u32));
            value["origin_rewrites"] = json!(program.origin_in_rewrite(id as u32));
            hir.push(value);
        }
        bindings = program
            .bindings
            .iter()
            .map(|b| json!({"namespace":b.kind,"span":b.span,"symbol":b.symbol}))
            .collect();
        statements = program
            .statements
            .iter()
            .map(|s| json!({"value":s.value,"symbol":s.symbol}))
            .collect();
    }
    json!({"ok":diagnostics.is_empty(),"root":tree.root,"nodes":nodes,"repairs":repairs,"coverage":coverage,"diagnostics":diagnostics,"hir":hir,"bindings":bindings,"statements":statements,"trace":[],"parse_ns":parse_ns,"stats":{"work":parsed.stats.work,"search_states":parsed.stats.search_states,"repair_count":parsed.stats.repair_count,"fallback_count":parsed.stats.fallback_count}})
}
