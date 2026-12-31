/* BLOCK_HEADER_BEGIN =======================================================================
File    : settings.rs
Updated : 2026-12-30

# Description
The two settings files: project.toml of a work folder and config.toml of the user.

# Notes and constraints
Every value has a default, so neither file is needed. A word that is not known is an error.
========================================================================= BLOCK_HEADER_END */

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use toml::{Table, Value};

use crate::nearest::nearest;
use crate::run::Context;

// ----------------------------------------------------------------------
/// The number of the work folder layout that this build reads.
// ----------------------------------------------------------------------
pub const FORMAT: i64 = 1;

// ------------------------------------------------------------
/// What a new work folder gets as its project.toml.
// ------------------------------------------------------------
pub(crate) const PROJECT_TEMPLATE: &str = "\
format = 1                       # layout of the work folder; kept by the tool

[versions]
keep = 20                        # recent versions to keep; 0 keeps all

[undo]
max_mb = 0                       # limit of the undo history; 0 lets the tool decide

[render]
size = 1024                      # longer side in pixels
views = [\"front\", \"side\", \"back\"]
shading = \"rendered\"             # wire | solid | textured | rendered | raytraced
background = \"#1c1e26\"

[light]
sun_direction = [-0.35, -0.72, 0.6]
sun_strength = 1.0
ambient = 0.4
shadows = true

[texture]
size = 2048                      # size of a new texture, at most 4096
padding = 8                      # pixels that colours reach past a UV border
";

// --------------------------------------------------------------------------------
/// The limit of the undo history where project.toml leaves it to the tool.
// --------------------------------------------------------------------------------
const UNDO_MB: u64 = 1024;
const SHADINGS: [&str; 5] = ["wire", "solid", "textured", "rendered", "raytraced"];
const LANGUAGES: [&str; 5] = ["auto", "en", "ko", "ja", "zh-CN"];

// ============================================================
/// What project.toml of a work folder says.
// ============================================================
#[derive(Clone, PartialEq, Debug)]
pub struct Project {
    // ------------------------------------------------------------
    /// Recent versions to keep; 0 keeps all.
    // ------------------------------------------------------------
    pub versions_keep: u32,

    // ----------------------------------------------------------------------
    /// Limit of the undo history as written; 0 leaves it to the
    /// tool.
    // ----------------------------------------------------------------------
    pub undo_max_mb: u64,

    // ------------------------------------------------------------
    /// Longer side of a picture in pixels.
    // ------------------------------------------------------------
    pub render_size: u32,

    // ------------------------------------------------------------
    /// The views a picture shows.
    // ------------------------------------------------------------
    pub render_views: Vec<String>,

    // ------------------------------------------------------------
    /// How surfaces are drawn.
    // ------------------------------------------------------------
    pub render_shading: String,

    // ------------------------------------------------------------
    /// The colour behind the model.
    // ------------------------------------------------------------
    pub render_background: [u8; 3],

    // ------------------------------------------------------------
    /// Towards the sun, with Z up.
    // ------------------------------------------------------------
    pub sun_direction: [f64; 3],

    // ------------------------------------------------------------
    /// How bright the sun is.
    // ------------------------------------------------------------
    pub sun_strength: f64,

    // ------------------------------------------------------------
    /// How bright the light from all around is.
    // ------------------------------------------------------------
    pub ambient: f64,

    // ------------------------------------------------------------
    /// Whether the sun casts shadows.
    // ------------------------------------------------------------
    pub shadows: bool,

    // ------------------------------------------------------------
    /// Size of a new texture.
    // ------------------------------------------------------------
    pub texture_size: u32,

    // ------------------------------------------------------------
    /// Pixels that colours reach past a UV border.
    // ------------------------------------------------------------
    pub texture_padding: u32,
}

// ============================================================
/// What config.toml of the user says.
// ============================================================
#[derive(Clone, PartialEq, Debug)]
pub struct User {
    // ------------------------------------------------------------
    /// Language of the screens.
    // ------------------------------------------------------------
    pub language: String,

    // ------------------------------------------------------------
    /// Size of what the viewer shows.
    // ------------------------------------------------------------
    pub ui_scale: f64,

    // ------------------------------------------------------------
    /// GPU memory to use; 0 leaves it to the tool.
    // ------------------------------------------------------------
    pub gpu_memory_mb: u64,

    // ------------------------------------------------------------
    /// Minutes without a command until the GPU is freed.
    // ------------------------------------------------------------
    pub idle_minutes: u64,

    // ------------------------------------------------------------
    /// Where Blender is; empty when not said.
    // ------------------------------------------------------------
    pub blender: String,
}

impl Project {
    // region: reading

    // ----------------------------------------------------------------------
    /// Read the text of a project.toml; `name` says which in errors.
    // ----------------------------------------------------------------------
    pub fn parse(text: &str, name: &str) -> Result<Project, String> {
        let mut root = Reader::new(parse(text, name)?, name, "");
        // Missing is the current layout, like every other value; misspelled is then found by name further down.
        let format = root.integer("format", FORMAT, 0, i64::MAX)?;
        if format != FORMAT {
            return Err(format!(
                "{name} is of layout {format}, but this build reads {FORMAT}; open the file again in a new folder"
            ));
        }

        let mut versions = root.table("versions")?;
        let mut undo = root.table("undo")?;
        let mut render = root.table("render")?;
        let mut light = root.table("light")?;
        let mut texture = root.table("texture")?;
        let out = Project {
            versions_keep: versions.integer("keep", 20, 0, 1_000_000)? as u32,
            undo_max_mb: undo.integer("max_mb", 0, 0, 1 << 40)? as u64,
            render_size: render.integer("size", 1024, 1, 16384)? as u32,
            render_views: render.words("views", &["front", "side", "back"])?,
            render_shading: render.one_of("shading", "rendered", &SHADINGS)?,
            render_background: render.colour("background", [0x1c, 0x1e, 0x26])?,
            sun_direction: light.direction("sun_direction", [-0.35, -0.72, 0.6])?,
            sun_strength: light.real("sun_strength", 1.0)?,
            ambient: light.real("ambient", 0.4)?,
            shadows: light.switch("shadows", true)?,
            texture_size: texture.integer("size", 2048, 1, 4096)? as u32,
            texture_padding: texture.integer("padding", 8, 0, 4096)? as u32,
        };

        for table in [root, versions, undo, render, light, texture] {
            table.finish()?;
        }
        Ok(out)
    }

    // ------------------------------------------------------------
    /// The limit of the undo history in bytes.
    // ------------------------------------------------------------
    pub fn undo_limit(&self) -> u64 {
        let mb = if self.undo_max_mb == 0 {
            UNDO_MB
        } else {
            self.undo_max_mb
        };
        mb.saturating_mul(1024 * 1024)
    }

    // endregion: reading
}

impl User {
    // region: reading

    // ----------------------------------------------------------------------
    /// The config.toml of the caller, with defaults where there is none.
    // ----------------------------------------------------------------------
    pub fn load(context: &Context) -> Result<User, String> {
        let Some(path) = user_file(context) else {
            return User::parse("", "config.toml");
        };
        let name = path.display().to_string();
        match fs::read_to_string(&path) {
            Ok(text) => User::parse(&text, &name),
            Err(e) if e.kind() == ErrorKind::NotFound => User::parse("", &name),
            Err(e) => Err(format!("{name}: {e}")),
        }
    }

    // ----------------------------------------------------------------------
    /// Read the text of a config.toml; `name` says which in errors.
    // ----------------------------------------------------------------------
    pub fn parse(text: &str, name: &str) -> Result<User, String> {
        let mut root = Reader::new(parse(text, name)?, name, "");
        let mut viewer = root.table("viewer")?;
        let mut worker = root.table("worker")?;
        let mut tools = root.table("tools")?;
        let out = User {
            language: root.one_of("language", "auto", &LANGUAGES)?,
            ui_scale: viewer.real("ui_scale", 1.0)?,
            gpu_memory_mb: worker.integer("gpu_memory_mb", 0, 0, 1 << 40)? as u64,
            idle_minutes: worker.integer("idle_minutes", 5, 0, 1 << 30)? as u64,
            blender: tools.text("blender", "")?,
        };

        for table in [root, viewer, worker, tools] {
            table.finish()?;
        }
        Ok(out)
    }

    // endregion: reading
}

// ----------------------------------------------------------------------
/// Where config.toml of the caller is, by the habits of the system.
// ----------------------------------------------------------------------
fn user_file(context: &Context) -> Option<PathBuf> {
    let under = |name: &str, rest: &str| context.var(name).map(|base| Path::new(base).join(rest));
    let folder = if cfg!(windows) {
        under("APPDATA", "modelique")
    } else if cfg!(target_os = "macos") {
        under("HOME", "Library/Application Support/modelique")
    } else {
        under("XDG_CONFIG_HOME", "modelique").or_else(|| under("HOME", ".config/modelique"))
    };
    folder.map(|folder| folder.join("config.toml"))
}

fn parse(text: &str, name: &str) -> Result<Table, String> {
    text.parse()
        .map_err(|e| format!("{name} cannot be read: {e}"))
}

// ================================================================================
/// One table of a settings file while its values are taken out of it.
// ================================================================================
struct Reader<'a> {
    table: Table,
    file: &'a str,
    // ----------------------------------------------------------------------
    /// The name of the table with a dot after it; empty for the top.
    // ----------------------------------------------------------------------
    prefix: String,
    known: Vec<&'static str>,
}

impl<'a> Reader<'a> {
    fn new(table: Table, file: &'a str, prefix: &str) -> Reader<'a> {
        Reader {
            table,
            file,
            prefix: prefix.into(),
            known: Vec::new(),
        }
    }

    fn take(&mut self, key: &'static str) -> Option<Value> {
        self.known.push(key);
        self.table.remove(key)
    }

    fn wrong(&self, key: &str, needs: &str) -> String {
        format!("{}: {}{key} needs {needs}", self.file, self.prefix)
    }

    fn table(&mut self, key: &'static str) -> Result<Reader<'a>, String> {
        let table = match self.take(key) {
            None => Table::new(),
            Some(Value::Table(table)) => table,
            Some(_) => return Err(self.wrong(key, "to be a table")),
        };
        Ok(Reader::new(
            table,
            self.file,
            &format!("{}{key}.", self.prefix),
        ))
    }

    fn integer(
        &mut self,
        key: &'static str,
        default: i64,
        least: i64,
        most: i64,
    ) -> Result<i64, String> {
        let value = match self.take(key) {
            None => return Ok(default),
            Some(value) => value.as_integer(),
        };
        let within = value.filter(|value| (least..=most).contains(value));
        within.ok_or_else(|| self.wrong(key, &format!("a whole number from {least} to {most}")))
    }

    // ------------------------------------------------------------
    /// A number that is not negative.
    // ------------------------------------------------------------
    fn real(&mut self, key: &'static str, default: f64) -> Result<f64, String> {
        let value = match self.take(key) {
            None => return Ok(default),
            Some(value) => number(&value),
        };
        value
            .filter(|value| *value >= 0.0)
            .ok_or_else(|| self.wrong(key, "a number that is not negative"))
    }

    fn switch(&mut self, key: &'static str, default: bool) -> Result<bool, String> {
        match self.take(key) {
            None => Ok(default),
            Some(value) => value
                .as_bool()
                .ok_or_else(|| self.wrong(key, "true or false")),
        }
    }

    fn text(&mut self, key: &'static str, default: &str) -> Result<String, String> {
        match self.take(key) {
            None => Ok(default.into()),
            Some(Value::String(text)) => Ok(text),
            Some(_) => Err(self.wrong(key, "a text")),
        }
    }

    fn one_of(
        &mut self,
        key: &'static str,
        default: &str,
        allowed: &[&str],
    ) -> Result<String, String> {
        let text = self.text(key, default)?;
        if allowed.contains(&text.as_str()) {
            return Ok(text);
        }

        let hint =
            nearest(&text, allowed.iter().copied()).map(|right| format!("; did you mean {right}?"));
        let needs = format!(
            "one of {}, not '{text}'{}",
            allowed.join(", "),
            hint.unwrap_or_default()
        );
        Err(self.wrong(key, &needs))
    }

    fn words(&mut self, key: &'static str, default: &[&str]) -> Result<Vec<String>, String> {
        let Some(value) = self.take(key) else {
            return Ok(default.iter().map(|word| word.to_string()).collect());
        };
        let words = value.as_array().and_then(|list| {
            list.iter()
                .map(|word| word.as_str().map(String::from))
                .collect::<Option<Vec<_>>>()
        });
        words.ok_or_else(|| self.wrong(key, "a list of texts"))
    }

    fn colour(&mut self, key: &'static str, default: [u8; 3]) -> Result<[u8; 3], String> {
        let Some(value) = self.take(key) else {
            return Ok(default);
        };
        let digits = value.as_str().and_then(|text| text.strip_prefix('#'));
        let digits = digits
            .filter(|digits| digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit()));
        let value = digits.and_then(|digits| u32::from_str_radix(digits, 16).ok());
        let [_, r, g, b] = value
            .ok_or_else(|| self.wrong(key, "a colour such as \"#1c1e26\""))?
            .to_be_bytes();
        Ok([r, g, b])
    }

    fn direction(&mut self, key: &'static str, default: [f64; 3]) -> Result<[f64; 3], String> {
        let Some(value) = self.take(key) else {
            return Ok(default);
        };
        let numbers = value
            .as_array()
            .and_then(|list| list.iter().map(number).collect::<Option<Vec<_>>>());
        let direction: Option<[f64; 3]> = numbers.and_then(|numbers| numbers.try_into().ok());
        direction
            .filter(|direction| direction.iter().any(|x| *x != 0.0))
            .ok_or_else(|| self.wrong(key, "three numbers, not all of them 0"))
    }

    // ------------------------------------------------------------
    /// Refuse what was not asked for.
    // ------------------------------------------------------------
    fn finish(self) -> Result<(), String> {
        let Some(key) = self.table.keys().next() else {
            return Ok(());
        };
        let hint = nearest(key, self.known.iter().copied());
        let hint = hint.map(|right| format!("; did you mean {}{right}?", self.prefix));
        Err(format!(
            "{}: there is no setting {}{key}{}",
            self.file,
            self.prefix,
            hint.unwrap_or_default()
        ))
    }
}

fn number(value: &Value) -> Option<f64> {
    value
        .as_float()
        .or_else(|| value.as_integer().map(|x| x as f64))
        .filter(|x| x.is_finite())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_says_the_defaults() {
        let written = Project::parse(PROJECT_TEMPLATE, "project.toml").unwrap();
        let empty = Project::parse("format = 1", "project.toml").unwrap();
        assert_eq!(written, empty);
        assert_eq!(written.undo_limit(), 1024 * 1024 * 1024);
    }

    #[test]
    fn unknown_words_are_refused_with_the_right_one() {
        let error = Project::parse("format = 1\n[undo]\nmax_md = 3", "project.toml").unwrap_err();
        assert!(
            error.contains("undo.max_md") && error.contains("did you mean undo.max_mb?"),
            "{error}"
        );
        let error = User::parse("langage = \"ko\"", "config.toml").unwrap_err();
        assert!(error.contains("did you mean language?"), "{error}");
        let error =
            Project::parse("format = 1\n[render]\nshading = \"sold\"", "project.toml").unwrap_err();
        assert!(error.contains("did you mean solid?"), "{error}");
    }

    #[test]
    fn a_missing_format_is_the_current_one_and_a_misspelled_one_is_named() {
        assert!(Project::parse("", "project.toml").is_ok());
        assert!(Project::parse("[undo]\nmax_mb = 3", "project.toml").is_ok());
        let error = Project::parse("fromat = 1", "project.toml").unwrap_err();
        assert!(error.contains("did you mean format?"), "{error}");
    }

    #[test]
    fn other_layouts_and_wrong_kinds_are_refused() {
        assert!(
            Project::parse("format = 2", "project.toml")
                .unwrap_err()
                .contains("layout 2")
        );
        assert!(
            Project::parse("format = 1\n[texture]\nsize = 8192", "p")
                .unwrap_err()
                .contains("texture.size")
        );
        assert!(
            User::parse("[viewer]\nui_scale = \"big\"", "c")
                .unwrap_err()
                .contains("viewer.ui_scale")
        );
    }
}
