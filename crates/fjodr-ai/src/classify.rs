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
    let t = folded.trim_start_matches(|c: char| !c.is_alphanumeric());
    const STARTS: &[&str] = &[
        "how ", "what ", "why ", "when ", "where ", "who ", "which ", "is ", "are ", "can ",
        "could ", "does ", "do ", "did ", "como ", "que ", "cual ", "cuando ", "donde ", "quien ",
        "por que", "porque ",
    ];
    STARTS.iter().any(|s| t.starts_with(s)) || t.ends_with('?')
}

const POLITE: &[&str] = &[
    "can you ",
    "could you ",
    "would you ",
    "puedes ",
    "podrias ",
    "me puedes ",
    "me podrias ",
];

/// "Can you …?" asks for something to be done, not for an answer.
fn asks_to_act(folded: &str) -> bool {
    let start = folded.trim_start_matches(|c: char| !c.is_alphanumeric());
    POLITE.iter().any(|p| start.starts_with(p))
}

fn is_project(folded: &str) -> bool {
    if starts_as_question(folded) && !asks_to_act(folded) {
        return false;
    }
    // Talking about software is not asking for it.
    const ABOUT: &[&str] = &[
        "explain",
        "describe",
        "summarize",
        "tell",
        "explica",
        "explicame",
        "explicar",
        "explicarme",
        "resume",
        "dime",
        "decirme",
        "cuentame",
        "no",
        "not",
        "don",
        "never",
        "nunca",
    ];
    if words(folded).iter().take(4).any(|w| ABOUT.contains(w)) {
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

    if makes_software(&words(folded)) {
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

/// A verb that makes something, followed closely by what it makes: "crea una app", but neither
/// "crea un acceso directo a la app" nor "abre la nueva app".
fn makes_software(words: &[&str]) -> bool {
    const ENGLISH: &[&str] = &[
        "create",
        "build",
        "develop",
        "make",
        "scaffold",
        "implement",
        "program",
    ];
    const SPANISH: &[&str] = &[
        "crea",
        "creame",
        "crear",
        "desarrolla",
        "desarrollar",
        "haz",
        "hazme",
        "hacer",
        "implementa",
        "implementar",
        "construye",
        "construir",
        "programa",
        "programar",
    ];
    const BEGIN: &[&str] = &["start", "begin", "empieza", "empezar", "inicia", "iniciar"];
    const PROJECT: &[&str] = &["project", "proyecto", "repository", "repositorio", "repo"];
    const SOFTWARE: &[&str] = &[
        "app",
        "application",
        "aplicacion",
        "website",
        "web",
        "webapp",
    ];
    // Before the verb: "how to build a website".
    const ASKING: &[&str] = &["how", "como", "why", "what", "que", "without", "sin"];
    // "haz una busqueda web", "make a web search", "make the app bigger".
    const OTHER: &[&str] = &[
        "search",
        "busqueda",
        "consulta",
        "captura",
        "screenshot",
        "resumen",
        "summary",
    ];
    const CHANGE: &[&str] = &["make", "haz", "hazme", "hacer"];
    const KNOWN: &[&str] = &["the", "this", "that", "la", "esta", "el", "este"];
    const LINKS: &[&str] = &[
        "to", "for", "in", "on", "of", "from", "with", "para", "en", "de", "del", "con", "al",
    ];
    words.iter().enumerate().any(|(i, verb)| {
        let spanish = SPANISH.contains(verb);
        let make = spanish || ENGLISH.contains(verb);
        if !(make || BEGIN.contains(verb)) || words[..i].iter().any(|w| ASKING.contains(w)) {
            return false;
        }
        let object: Vec<_> = words[i + 1..]
            .iter()
            .take(5)
            .take_while(|w| !LINKS.contains(w) && !(spanish && **w == "a"))
            .collect();
        if object.iter().any(|w| OTHER.contains(w))
            || CHANGE.contains(verb) && object.first().is_some_and(|w| KNOWN.contains(w))
        {
            return false;
        }
        object
            .iter()
            .any(|w| PROJECT.contains(w) || make && SOFTWARE.contains(w))
    })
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
        "change",
        "set",
        "turn",
        "enable",
        "disable",
        "update",
        "download",
        "run",
        "kill",
        "pon",
        "ponme",
        "quita",
        "sube",
        "baja",
        "mata",
        "apaga",
        "enciende",
    ];
    // Spanish verbs change their ending: "instálame", "actualiza", "desactivar".
    const STEMS: &[&str] = &[
        "instal",
        "desinstal",
        "configur",
        "reinici",
        "arregl",
        "elimin",
        "renombr",
        "activa",
        "desactiv",
        "actualiz",
        "descarg",
        "ejecut",
        "cambia",
        "conecta",
        "desconect",
    ];
    let acts = words(folded)
        .iter()
        .any(|w| OPS.contains(w) || STEMS.iter().any(|s| w.starts_with(s)));
    if (asks_to_act(folded) || !starts_as_question(folded)) && acts {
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
            ("Crea una aplicación para mis recetas", false, Kind::Project),
            ("hazme un proyecto nuevo", false, Kind::Project),
            ("haz una pequeña web", false, Kind::Project),
            ("Can you build a new project?", false, Kind::Project),
            ("¿Podrías desarrollar una app?", false, Kind::Project),
            ("I want to create an app like Spotify", false, Kind::Project),
            ("Haz una búsqueda web", false, Kind::Light),
            ("make a web search about foxes", false, Kind::Light),
            ("No quiero crear un proyecto", false, Kind::Standard),
            ("Explain how to build a website", false, Kind::Light),
            (
                "can you tell me how to build a website?",
                false,
                Kind::Light,
            ),
            ("explica el refactor del módulo", false, Kind::Light),
            ("make the app fullscreen", false, Kind::Light),
            ("crea un reporte de WhatsApp", false, Kind::Standard),
            (
                "crea un acceso directo a la app Spotify",
                false,
                Kind::Standard,
            ),
            ("abre la nueva app de notas", false, Kind::Standard),
            ("start the music app", false, Kind::Light),
            (
                "haz un resumen de la segunda guerra mundial",
                false,
                Kind::Light,
            ),
            ("¿Puedes instalar ripgrep?", false, Kind::Standard),
            ("pon el volumen al 50 %", false, Kind::Standard),
            ("desactívame el bluetooth", false, Kind::Standard),
            (
                "¿Quién descargó el módulo del Apolo 11?",
                false,
                Kind::Light,
            ),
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
