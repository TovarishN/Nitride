use crate::semantic::incremental::Revision;
use crate::*;

#[derive(Debug)]
pub struct RecoveredAnalysis<'g> {
    pub program: Option<Program<'g>>,
    pub diagnostics: Vec<Diagnostic>,
}

pub fn compile_recovering<'g>(
    language: &'g Language<'g>,
    parsed: &RecoveredParse<'g>,
    limits: Limits,
) -> RecoveredAnalysis<'g> {
    compile_editor_tree(language, &parsed.tree, limits, None)
}

pub(crate) fn compile_editor_tree<'g>(
    language: &'g Language<'g>,
    tree: &SyntaxTree<'g>,
    limits: Limits,
    revision: Option<&mut Revision<'_, 'g>>,
) -> RecoveredAnalysis<'g> {
    let mut analysis = compile_program(language, tree, limits, revision);
    analysis
        .diagnostics
        .extend(crate::rule_diagnostics(language, tree));
    analysis
}

fn compile_program<'g>(
    language: &'g Language<'g>,
    tree: &SyntaxTree<'g>,
    limits: Limits,
    revision: Option<&mut Revision<'_, 'g>>,
) -> RecoveredAnalysis<'g> {
    if language.profile == Profile::SyntaxOnly {
        return RecoveredAnalysis {
            program: None,
            diagnostics: tree
                .recovery()
                .map_or_else(Vec::new, |r| r.diagnostics.clone()),
        };
    }
    match crate::semantic::compile_mode_with_revision(language, tree, limits, true, revision) {
        Ok(program) => RecoveredAnalysis {
            diagnostics: program.diagnostics().to_vec(),
            program: Some(program),
        },
        Err(error) => {
            let mut diagnostics = tree
                .recovery()
                .map_or_else(Vec::new, |r| r.diagnostics.clone());
            diagnostics.push(error);
            RecoveredAnalysis {
                program: None,
                diagnostics,
            }
        }
    }
}
