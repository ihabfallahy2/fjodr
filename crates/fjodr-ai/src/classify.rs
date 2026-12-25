//! Instant, local classification of one user message. Accents and case are ignored.

use fjodr_proto::Tier;

/// A message longer than this is treated as standard work.
pub const LONG_MESSAGE: usize = 480;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Light,
    Standard,
    Project,
}

impl Kind {
    pub fn tier(self) -> Tier {
        match self {
            Kind::Light => Tier::Light,
            Kind::Standard => Tier::Standard,
            Kind::Project => Tier::Strong,
        }
    }
}

/// Picks the kind of `text`. Attachments always make it at least standard, never a project panel.
pub fn classify(text: &str, attached: bool) -> Kind {
    let folded = fold(text);
    if !attached && is_project(&folded) {
        return Kind::Project;
    }
    if attached || is_standard(&folded, text) {
        Kind::Standard
    } else {
        Kind::Light
    }
}

/// Raises `floor` so a conversation never steps down by itself.
pub fn raise(floor: Tier, kind: Kind) -> Tier {
    floor.max(kind.tier())
}

fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        for d in c.to_lowercase() {
            out.push(strip_accent(d));
        }
    }
    out
}

fn strip_accent(c: char) -> char {
    match c {
        'á' | 'à' | 'ä' | 'â' | 'ã' => 'a',
        'é' | 'è' | 'ë' | 'ê' => 'e',
        'í' | 'ì' | 'ï' | 'î' => 'i',
        'ó' | 'ò' | 'ö' | 'ô' | 'õ' => 'o',
        'ú' | 'ù' | 'ü' | 'û' => 'u',
        'ñ' => 'n',
        'ç' => 'c',
        other => other,
    }
}

fn words(folded: &str) -> Vec<&str> {
    folded
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect()
}

fn has_word(folded: &str, word: &str) -> bool {
    words(folded).contains(&word)
}

fn has_phrase(folded: &str, phrase: &str) -> bool {
    folded.contains(phrase)
}

fn starts_as_question(folded: &str) -> bool {
    let t = folded.trim_start();
    const STARTS: &[&str] = &[
        "how ", "what ", "why ", "when ", "where ", "who ", "which ", "is ", "are ", "can ",
        "could ", "does ", "do ", "did ", "como ", "que ", "cual ", "cuando ", "donde ", "quien ",
        "por que", "porque ",
    ];
    STARTS.iter().any(|s| t.starts_with(s)) || t.ends_with('?')
}

fn is_project(folded: &str) -> bool {
    if starts_as_question(folded) {
        return false;
    }
    // Creating a file, folder or directory is a computer change, not a software project.
    if (has_word(folded, "file")
        || has_word(folded, "folder")
        || has_word(folded, "directory")
        || has_word(folded, "archivo")
        || has_word(folded, "carpeta")
        || has_word(folded, "directorio"))
        && !has_word(folded, "project")
        && !has_word(folded, "proyecto")
    {
        return false;
    }

    let software = [
        "project",
        "proyecto",
        "app",
        "application",
        "aplicacion",
        "website",
        "web site",
        "sitio web",
        "repository",
        "repositorio",
        "repo",
        "codebase",
    ];
    let make = [
        "create",
        "build",
        "develop",
        "make",
        "start",
        "scaffold",
        "implement",
        "write",
        "crea",
        "crear",
        "desarrolla",
        "desarrollar",
        "hacer",
        "haz",
        "empieza",
        "empezar",
        "implementa",
        "implementar",
        "construye",
        "construir",
        "nuevo",
        "nueva",
        "new",
    ];
    let asks_make = make
        .iter()
        .any(|w| has_word(folded, w) || has_phrase(folded, w));
    let names_software = software
        .iter()
        .any(|w| has_word(folded, w) || has_phrase(folded, w));
    if asks_make && names_software {
        return true;
    }
    if (has_word(folded, "feature")
        || has_word(folded, "funcionalidad")
        || has_phrase(folded, "nueva funcion"))
        && (has_word(folded, "add")
            || has_word(folded, "implement")
            || has_word(folded, "create")
            || has_word(folded, "anadir")
            || has_word(folded, "agregar")
            || has_word(folded, "implementar")
            || has_word(folded, "crear"))
    {
        return true;
    }
    has_word(folded, "refactor")
        || has_word(folded, "refactoriza")
        || has_word(folded, "refactorizar")
        || has_phrase(folded, "refactor ")
}

fn is_standard(folded: &str, original: &str) -> bool {
    if original.chars().count() >= LONG_MESSAGE {
        return true;
    }
    if original.contains("```") || looks_like_code(original) {
        return true;
    }
    const OPS: &[&str] = &[
        "create",
        "delete",
        "remove",
        "move",
        "rename",
        "install",
        "configure",
        "config",
        "open",
        "restart",
        "fix",
        "uninstall",
        "copy",
        "chmod",
        "mkdir",
        "rm",
        "mv",
        "crea",
        "crear",
        "borra",
        "borrar",
        "elimina",
        "eliminar",
        "mueve",
        "mover",
        "renombra",
        "renombrar",
        "instala",
        "instalar",
        "configura",
        "configurar",
        "abre",
        "abrir",
        "reinicia",
        "reiniciar",
        "arregla",
        "arreglar",
        "corrige",
        "corregir",
    ];
    if !starts_as_question(folded) && OPS.iter().any(|w| has_word(folded, w)) {
        return true;
    }
    has_phrase(folded, "does not work")
        || has_phrase(folded, "doesn't work")
        || has_phrase(folded, "not working")
        || has_phrase(folded, "no funciona")
        || has_phrase(folded, "why doesn't")
        || has_phrase(folded, "why does not")
        || has_phrase(folded, "por que no funciona")
}

fn looks_like_code(text: &str) -> bool {
    const MARKS: &[&str] = &[
        "fn ",
        "def ",
        "function ",
        "impl ",
        "class ",
        "#include",
        "pub fn",
        "console.log",
        "#!/",
        "=>",
        "SELECT ",
        "from typing",
    ];
    MARKS.iter().any(|m| text.contains(m))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table() {
        let rows: &[(&str, bool, Kind)] = &[
            ("What is the capital of France?", false, Kind::Light),
            ("¿Cuál es la capital de España?", false, Kind::Light),
            ("CUAL ES LA CAPITAL DE ESPANA", false, Kind::Light),
            ("hello", false, Kind::Light),
            ("hola", false, Kind::Light),
            ("thanks", false, Kind::Light),
            ("create a folder called notes", false, Kind::Standard),
            ("Crea un archivo en el escritorio", false, Kind::Standard),
            ("delete the temporary files", false, Kind::Standard),
            ("instala ripgrep", false, Kind::Standard),
            ("why doesn't the wifi work?", false, Kind::Standard),
            ("por qué no funciona el sonido", false, Kind::Standard),
            ("please restart the service", false, Kind::Standard),
            ("fn main() { println!(\"hi\"); }", false, Kind::Standard),
            ("see this:\n```\nlet x = 1;\n```", false, Kind::Standard),
            ("What is the capital of France?", true, Kind::Standard),
            ("Create a new project for a notes app", false, Kind::Project),
            ("desarrolla un sitio web para el club", false, Kind::Project),
            ("build a website", false, Kind::Project),
            ("start a new repository", false, Kind::Project),
            ("implement a login feature", false, Kind::Project),
            ("refactor the parser", false, Kind::Project),
            ("Refactoriza el modulo de busqueda", false, Kind::Project),
            ("how do I create a project in Rust?", false, Kind::Light),
            ("¿Cómo creo un repositorio?", false, Kind::Light),
            ("Create a new project for a notes app", true, Kind::Standard),
        ];
        for (text, attached, want) in rows {
            assert_eq!(
                classify(text, *attached),
                *want,
                "{text:?} attached={attached}"
            );
        }
        let long = "a".repeat(LONG_MESSAGE);
        assert_eq!(classify(&long, false), Kind::Standard);
        assert_eq!(raise(Tier::Standard, Kind::Light), Tier::Standard);
        assert_eq!(raise(Tier::Light, Kind::Standard), Tier::Standard);
        assert_eq!(raise(Tier::Light, Kind::Project), Tier::Strong);
    }
}
