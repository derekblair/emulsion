//! `em example`: finished films to start from. They come with the program, so
//! that nobody needs the repository to have one.

use crate::answer::{Answer, End, Wrong};
use crate::args::Args;
use std::path::Path;

macro_rules! films {
    ($($name:literal)*) => {
        &[$(($name, include_str!(concat!("../../../scenes/", $name, ".em")))),*]
    };
}

/// All that are in `scenes`: their names and texts.
const FILMS: &[(&str, &str)] = films![
    "beach" "breakfast" "brook" "bubble" "calm" "candle" "cateye" "cliffs" "coffee" "curtain" "dandelion" "deepseekpool" "desk" "dew" "dipper" "dominoes"
    "evening" "flag" "forest" "freighter" "glitter" "goodnight" "honey" "kimipool" "kimisea" "kitchen" "lake" "lamps" "lastlight" "latte" "mirrors" "mountainlake" "nanoseconds" "number27"
    "ocean" "orrery" "parts" "pines" "plates" "pool" "qwenpool" "rain" "splash" "sunflowers" "sunset" "sunshower" "sushi" "tablecloth" "waterfall" "whisky"
    "window"
];

pub fn example(args: &Args, answer: &Answer) -> Result<End, Wrong> {
    let name = args.file();
    if name.is_empty() {
        answer.line(list());
        return Ok(End::Good);
    }
    let name = name.strip_suffix(".em").unwrap_or(name);
    let Some((_, text)) = FILMS.iter().find(|f| f.0 == name) else {
        let near = em_lang::hint(name, FILMS.iter().map(|f| f.0));
        return Err(format!("there is no example '{name}'{near}; em example lists them").into());
    };
    answer.line(text.trim_end());
    Ok(End::Good)
}

/// For who names a film without its ending, or an example where a file is wanted.
pub fn hint(file: &str) -> String {
    let there = |f: &str| Path::new(f).exists();
    if there(&format!("{file}.em")) {
        return format!(" (did you mean {file}.em?)");
    }
    // The front page calls them `scenes/sunset.em`.
    let name = file.rsplit(['/', '\\']).next().unwrap_or(file);
    let name = name.strip_suffix(".em").unwrap_or(name);
    // Nobody is told to write over a film of their own.
    let known = FILMS.iter().any(|f| f.0 == name) && !there(&format!("{name}.em"));
    if known { format!("; em example {name} > {name}.em writes the example of this name") } else { String::new() }
}

/// Every name with what its film says of itself.
fn list() -> String {
    FILMS.iter().map(|(name, text)| format!("{name}: {}", about(text))).collect::<Vec<_>>().join("\n")
}

/// The first sentence of the comment that a film begins with.
fn about(text: &str) -> String {
    let said: Vec<&str> = text.lines().map_while(|l| l.strip_prefix("// ")).collect();
    let said = said.join(" ");
    said.split_inclusive(". ").next().unwrap_or_default().trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_example_asked_for_as_a_file_is_pointed_to() {
        let missing = |file: &str| Args::parse(["look", file].map(String::from).into_iter()).unwrap().source().unwrap_err();
        for asked in ["sunset", "sunset.em", "no/such/sunset.em", ".\\sunset.em"] {
            assert!(missing(asked).ends_with("; em example sunset > sunset.em writes the example of this name"), "{}", missing(asked));
        }
        assert!(missing("no/such/film.em").starts_with("no/such/film.em: ") && !missing("no/such/film.em").contains("em example"));
        // One's own film of that name is not to be written over.
        let own = std::env::temp_dir().join(format!("em-own-{}", std::process::id()));
        std::fs::create_dir_all(own.join("rain.em")).unwrap();
        std::fs::write(own.join("coffee.em"), "mug\n").unwrap();
        let [forgot, folder] = ["coffee", "rain.em"].map(|f| missing(own.join(f).to_str().unwrap()));
        std::fs::remove_dir_all(&own).unwrap();
        assert!(forgot.ends_with("coffee.em?)") && !forgot.contains("em example") && !folder.contains("em example"), "{forgot} {folder}");
    }

    #[test]
    fn every_scene_is_an_example() {
        let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../../scenes");
        let mut there: Vec<String> = std::fs::read_dir(folder).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).collect();
        there.sort();
        assert_eq!(FILMS.iter().map(|f| format!("{}.em", f.0)).collect::<Vec<_>>(), there);
        for line in list().lines() {
            let (name, about) = line.split_once(": ").unwrap();
            assert!(about.len() > 10 && about.ends_with('.') && !about.contains(". "), "{name} begins with a sentence that says what it shows: {about}");
        }
    }
}
