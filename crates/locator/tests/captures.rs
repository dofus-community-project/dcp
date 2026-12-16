//! Checks the locator against real screenshots of the game.
//!
//! Screenshots show a player's character and chat, so they are never committed. Point
//! `LOCATOR_CAPTURES` at a folder holding the two series described below to run these tests;
//! without it they pass without checking anything.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::Instant;

use locator::{expected_scale, find, history_button, find_near, market_rows, normalised, GameWindow, Screen, PRINT};

struct Picture {
    pixels: Vec<u8>,
    width: usize,
    height: usize,
    channels: usize,
}

impl Picture {
    fn load(path: &Path) -> Self {
        let mut decoder = png::Decoder::new(File::open(path).expect("readable capture"));
        decoder.set_transformations(png::Transformations::normalize_to_color8());
        let mut reader = decoder.read_info().expect("png header");
        let mut pixels = vec![0; reader.output_buffer_size()];
        let info = reader.next_frame(&mut pixels).expect("png data");
        Self { pixels, width: info.width as usize, height: info.height as usize, channels: info.color_type.samples() }
    }

    fn screen(&self) -> Screen<'_> {
        Screen::new(&self.pixels, self.width, self.height, self.channels)
    }

    fn pixel(&self, x: usize, y: usize) -> [u8; 3] {
        let at = (y * self.width + x) * self.channels;
        [self.pixels[at], self.pixels[at + 1], self.pixels[at + 2]]
    }

    fn paint(&mut self, x: usize, y: usize, color: [u8; 3]) {
        let at = (y * self.width + x) * self.channels;
        self.pixels[at..at + 3].copy_from_slice(&color);
    }
}

fn captures(folder: &Path) -> Vec<(String, PathBuf)> {
    let mut out: Vec<_> = std::fs::read_dir(folder)
        .expect("capture folder")
        .map(|entry| entry.expect("entry").path())
        .filter_map(|path| {
            let name = path.file_name()?.to_str()?.to_owned();
            (name.ends_with(".png") && name.as_bytes()[0].is_ascii_digit()).then_some((name, path))
        })
        .collect();
    out.sort();
    out
}

/// First series, at the root: every window where the player usually keeps it, full-size game.
#[test]
fn windows_are_found_where_they_are_and_nowhere_else() {
    let Ok(folder) = std::env::var("LOCATOR_CAPTURES") else {
        return;
    };
    // Capture number → the window it shows, its left and top edges, its width.
    let expected = [
        ("02", GameWindow::Market, (758, 220), 1045),
        ("03", GameWindow::Market, (758, 220), 1045),
        ("04", GameWindow::Market, (758, 220), 1045),
        ("07", GameWindow::Market, (758, 220), 1045),
        ("05", GameWindow::Forge, (348, 220), 1239),
        ("09", GameWindow::Crusher, (745, 220), 527),
        ("11", GameWindow::Crusher, (745, 220), 527),
        ("13", GameWindow::Recipes, (441, 200), 650),
        ("14", GameWindow::Recipes, (441, 200), 650),
    ];
    let mut slowest = 0u128;
    let mut checked = 0;
    for (name, path) in captures(Path::new(&folder)) {
        let picture = Picture::load(&path);
        // A whole look, as the overlay makes it: the picture taken in, every window looked for.
        let started = Instant::now();
        let screen = picture.screen();
        let found: Vec<_> = GameWindow::ALL.into_iter().map(|window| (window, find(&screen, window, 1.0))).collect();
        slowest = slowest.max(started.elapsed().as_millis());
        for (window, found) in found {
            checked += 1;
            // Captures not listed above are only timed.
            let Some((_, shown, corner, width)) = expected.iter().find(|(prefix, ..)| name.starts_with(prefix)) else {
                continue;
            };
            match found {
                Some(located) if window == *shown => {
                    assert!((located.x - corner.0).abs() <= 1 && (located.y - corner.1).abs() <= 1, "{name}: {located:?}");
                    assert!(located.width.abs_diff(*width) <= 2, "{name}: {located:?}");
                }
                Some(located) => panic!("{window:?} wrongly found in {name}: {located:?}"),
                None => assert!(window != *shown, "{window:?} not found in {name}"),
            }
        }
    }
    assert!(checked > 0, "no capture found in {folder}");
    println!("{checked} searches, slowest look over the four windows {slowest} ms");
}

/// The same windows with their titles rubbed out and replaced by others, as in a game played
/// in another language: they are found at the same places.
#[test]
fn windows_are_found_whatever_language_their_titles_are_written_in() {
    let Ok(folder) = std::env::var("LOCATOR_CAPTURES") else {
        return;
    };
    let mut checked = 0;
    for (name, path) in captures(Path::new(&folder)) {
        let mut picture = Picture::load(&path);
        let found: Vec<_> = GameWindow::ALL.into_iter().filter_map(|window| find(&picture.screen(), window, 1.0)).collect();
        for located in &found {
            let (left, top, width) = (located.x as usize, located.y as usize, located.width as usize);
            let header = picture.pixel(left + 15, top + 25);
            // The middle of the header, where the title is, painted over; then a longer title.
            for y in top + 8..top + 44 {
                for x in left + width / 5..left + width * 4 / 5 {
                    let white = (18..36).contains(&(y - top)) && (left + width / 4..left + width * 3 / 4).contains(&x) && (x - left - width / 4) % 23 < 15;
                    picture.paint(x, y, if white { [250, 250, 250] } else { header });
                }
            }
        }
        for located in found {
            let again = find(&picture.screen(), located.window, 1.0).unwrap_or_else(|| panic!("{name}: {:?} lost with another title", located.window));
            assert_eq!((again.x, again.y, again.width), (located.x, located.y, located.width), "{name}");
            checked += 1;
        }
    }
    assert!(checked >= 11, "only {checked} windows checked");
}

/// Second series, in `serie2`: the marketplace dragged elsewhere, then a smaller game window.
#[test]
fn windows_are_followed_when_moved_and_when_the_game_is_resized() {
    let Ok(folder) = std::env::var("LOCATOR_CAPTURES") else {
        return;
    };
    let series = captures(&Path::new(&folder).join("serie2"));
    let picture = |prefix: &str| {
        Picture::load(&series.iter().find(|(name, _)| name.starts_with(prefix)).expect("capture present").1)
    };
    for (prefix, corner) in [("01", (135, 437)), ("03", (135, 383)), ("04", (135, 383)), ("05", (135, 383))] {
        let moved = picture(prefix);
        let located = find(&moved.screen(), GameWindow::Market, 1.0).expect("moved marketplace");
        assert!((located.x - corner.0).abs() <= 1 && (located.y - corner.1).abs() <= 1, "{prefix}: {located:?}");
        assert!(located.width.abs_diff(1045) <= 2, "{prefix}: {located:?}");
    }
    // Smaller game window: left edge and width measured by hand on the captures.
    for (prefix, window, left, width) in [("02", GameWindow::Market, 97, 751), ("06", GameWindow::Forge, 513, 889)] {
        let smaller = picture(prefix);
        let screen = smaller.screen();
        assert!(find(&screen, window, 1.0).is_none());
        let guess = expected_scale(screen.width() as u32, screen.height() as u32);
        let started = Instant::now();
        let located = find_near(&screen, window, guess).expect("window at another interface size");
        println!("{prefix}: guess {guess:.2}, {located:?}, {} ms", started.elapsed().as_millis());
        assert!((located.x - left).abs() <= 2 && located.width.abs_diff(width) <= 3, "{prefix}: {located:?}");
        for other in GameWindow::ALL {
            assert!(other == window || find_near(&screen, other, guess).is_none(), "{prefix}: {other:?} wrongly found");
        }
        let again = find(&screen, window, located.title_scale).expect("found again at the known size");
        assert_eq!((again.x, again.y, again.width), (located.x, located.y, located.width));
    }
}

/// The rows of the marketplace's list are recognised by their icons. Needs, besides the
/// captures, the icons' prints as the price service serves them (`LOCATOR_ICONS`) and the game
/// data that names the items (`LOCATOR_GAME`); both are kept out of the repository.
#[test]
fn list_rows_are_recognised_by_their_icons() {
    use base64::Engine;
    let (Ok(folder), Ok(icons), Ok(game)) = (std::env::var("LOCATOR_CAPTURES"), std::env::var("LOCATOR_ICONS"), std::env::var("LOCATOR_GAME")) else {
        return;
    };
    let read = |path: &str| -> serde_json::Value { serde_json::from_str(&std::fs::read_to_string(path).expect("readable file")).expect("json") };
    let (icons, game) = (read(&icons), read(&game));
    let prints: Vec<(u64, Vec<f32>)> = icons["icons"]
        .as_object()
        .expect("icons")
        .iter()
        .filter_map(|(icon, encoded)| {
            let bytes = base64::engine::general_purpose::STANDARD.decode(encoded.as_str()?).ok()?;
            (bytes.len() == PRINT).then(|| (icon.parse().unwrap(), normalised(bytes.iter().map(|byte| f32::from(*byte as i8)).collect())))
        })
        .collect();
    // Items by icon, restricted to one type of item: what a list of that type can show.
    let names_of = |kind: u64, icon: u64| -> Vec<String> {
        icons["items"]
            .as_object()
            .unwrap()
            .iter()
            .filter(|(item, of)| of.as_u64() == Some(icon) && game["items"][item.as_str()][2].as_u64() == Some(kind))
            .map(|(item, _)| game["items"][item.as_str()][0].as_str().unwrap().to_owned())
            .collect()
    };
    let type_of = |name: &str| game["types"].as_object().unwrap().iter().find(|(_, label)| label.as_str() == Some(name)).map(|(id, _)| id.parse::<u64>().unwrap()).expect("type");
    let (amulet, ring) = (type_of("Amulette"), type_of("Anneau"));
    let cases: [(&str, &str, u64, [&str; 8]); 3] = [
        ("serie2", "03", amulet, ["Amulette Tude", "Amulette de l'intrépide", "Grenouillette", "Koliet Aclou", "Le S'Mesme", "Pendentif du Hibou Chétif", "Amulette de l'Aventurier", "La Larme du Bouftou"]),
        ("serie2", "05", amulet, ["Pendentif mignon de Koutoulou", "Talisman Glouti", "Talisman Igans", "Talisman Songe", "Torque de Ravageur", "Torquistik", "Écharpe de Servitude", "Étreinte Végétale"]),
        ("", "02", ring, ["Alliance", "Anneau Rexik", "Anneau de l'Audacieux", "Anneau de l'intrépide", "Artefact Air", "Artefact Eau", "Artefact Feu", "Artefact Lumière"]),
    ];
    let (mut right, mut wrong, mut unsure) = (0, 0, 0);
    for (sub, prefix, kind, expected) in cases {
        let series = captures(&Path::new(&folder).join(sub));
        let picture = Picture::load(&series.iter().find(|(name, _)| name.starts_with(prefix)).expect("capture present").1);
        let screen = picture.screen();
        let window = find(&screen, GameWindow::Market, 1.0).expect("marketplace");
        let started = Instant::now();
        let rows = market_rows(&screen, &window, false);
        let candidates: Vec<&(u64, Vec<f32>)> = prints.iter().filter(|(icon, _)| !names_of(kind, *icon).is_empty()).collect();
        // Eight whole rows; a ninth, cut by the bottom of the list, shows too little to be read.
        assert_eq!(rows.len(), 8, "{prefix}: rows at {:?}", rows.iter().map(|row| row.top).collect::<Vec<_>>());
        for (row, wanted) in rows.iter().zip(expected) {
            let (icon, alike) = candidates.iter().map(|(icon, print)| (*icon, row.alike(print))).max_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
            let names = names_of(kind, icon);
            let verdict = if alike < 0.90 { unsure += 1; "unsure" } else if names.iter().any(|name| name == wanted) { right += 1; "right" } else { wrong += 1; "WRONG" };
            println!("{prefix} {wanted:32} -> {:32} {alike:.2} {verdict}", names.join(" / "));
        }
        println!("{prefix}: {} candidates, {} ms", candidates.len(), started.elapsed().as_millis());
    }
    println!("right {right}, wrong {wrong}, unsure {unsure}");
    // The one row "recognised as another item" is the reference's mistake, not the eye's: the
    // game draws for the Talisman Songe the icon the reference gives to another amulet. The
    // application corrects such cases from the player's own clicks.
    assert!(wrong <= 1, "{wrong} rows recognised as another item");
    assert!(right >= 22, "only {right} rows recognised");
}

/// The button of an item's price history is found on the item's panel, and nothing is taken
/// for it on the marketplace's own list.
#[test]
fn the_price_history_button_is_found_where_it_is() {
    let Ok(folder) = std::env::var("LOCATOR_CAPTURES") else {
        return;
    };
    for (name, path) in captures(Path::new(&folder)) {
        let picture = Picture::load(&path);
        let began = Instant::now();
        let found = history_button(&picture.screen(), 1.0);
        println!("{name}: {found:?} in {:?}", began.elapsed());
        match &name[..2] {
            "03" => assert_eq!(found, Some((455, 341)), "{name}"),
            "02" | "05" | "08" | "09" | "10" => assert_eq!(found, None, "{name}"),
            _ => {}
        }
    }
}

/// The marketplace partly out of sight: under another window of the game (the inventory, an
/// item's panel), or beyond an edge of the screen. Pictures named `<case>_<x>_<y>.png` (where
/// it is) or `<case>_none.png` (it is not there), made from a recorded visit, in the folder
/// `LOCATOR_HIDDEN` points at: never committed, like every picture of the game. At the size it
/// was found at before, it is found again by what shows of it, and nowhere else.
#[test]
fn a_marketplace_partly_out_of_sight_is_found_by_what_shows_of_it() {
    let Ok(folder) = std::env::var("LOCATOR_HIDDEN") else {
        return;
    };
    let mut cases: Vec<PathBuf> = std::fs::read_dir(&folder).expect("cases").map(|entry| entry.expect("entry").path()).filter(|path| path.extension().is_some_and(|e| e == "png")).collect();
    cases.sort();
    assert!(!cases.is_empty(), "no case in {folder}");
    let mut missed = Vec::new();
    let total = cases.len();
    for path in cases {
        let name = path.file_stem().and_then(|stem| stem.to_str()).expect("name").to_owned();
        let mut parts = name.rsplitn(3, '_');
        let expected = match (parts.next(), parts.next()) {
            (Some("none"), _) => None,
            (Some(y), Some(x)) => Some((x.parse::<i32>().expect("x"), y.parse::<i32>().expect("y"))),
            _ => panic!("{name}: not a case"),
        };
        let picture = Picture::load(&path);
        let began = Instant::now();
        let found = find(&picture.screen(), GameWindow::Market, 1.0);
        println!("{name}: {:?} in {:?}", found.map(|at| (at.x, at.y, at.width, at.score, at.shown)), began.elapsed());
        let right = match expected {
            Some((x, y)) => found.is_some_and(|at| (at.x - x).abs() <= 2 && (at.y - y).abs() <= 2 && at.width == 1045),
            None => found.is_none(),
        };
        if !right {
            missed.push(name);
        }
    }
    println!("{} of {total} cases right; missed: {missed:?}", total - missed.len());
    assert!(missed.is_empty());
}
