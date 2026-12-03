use std::io::{self, IsTerminal, Write};

use image::{DynamicImage, Rgba, RgbaImage};
use terminal_size::{Width, terminal_size};

const MASCOT_PNG: &[u8] = include_bytes!("../assets/shrimp-mascot.png");

const ALPHA_CUTOFF: u8 = 28;
const MASCOT_COLS: u32 = 36;
const DEFAULT_COLS: u16 = 80;

const ORANGE: (u8, u8, u8) = (0xf2, 0x5c, 0x05);
const WHITE: (u8, u8, u8) = (0xff, 0xff, 0xff);
const GREEN: (u8, u8, u8) = (0x99, 0xff, 0x99);
const CYAN: (u8, u8, u8) = (0x5b, 0xc0, 0xeb);
const DIM: (u8, u8, u8) = (0x8b, 0x92, 0x98);
const CARD_BG: (u8, u8, u8) = (0x14, 0x18, 0x1e);

pub fn print_welcome(out: &mut impl Write) -> io::Result<()> {
    if use_rich_banner() && print_rich_banner(out).is_ok() {
        return Ok(());
    }
    print_text_banner(out)
}

fn use_rich_banner() -> bool {
    match std::env::var("SHRIMP_CLI_BANNER").ok().as_deref() {
        Some("text") => return false,
        Some("rich") => return true,
        _ => {}
    }
    if std::env::var_os("NO_COLOR").is_some() {
        return false;
    }
    if std::env::var_os("TERM").is_some_and(|t| t == "dumb") {
        return false;
    }
    io::stdout().is_terminal()
}

fn terminal_cols() -> u16 {
    terminal_size()
        .map(|(Width(w), _)| w.max(48))
        .unwrap_or(DEFAULT_COLS)
}

fn print_rich_banner(out: &mut impl Write) -> io::Result<()> {
    let img = image::load_from_memory(MASCOT_PNG).map_err(io::Error::other)?;
    let term_w = terminal_cols() as u32;
    let art_cols = MASCOT_COLS.min(term_w.saturating_sub(42).max(28));
    let art_lines = render_mascot_lines(&img, art_cols);
    let card = welcome_card_lines();
    let rows = art_lines.len().max(card.len());
    let gap = "   ";

    writeln!(out)?;
    for i in 0..rows {
        if let Some(line) = art_lines.get(i) {
            write!(out, "{line}")?;
        } else {
            write!(out, "{}", " ".repeat(art_cols as usize))?;
        }
        if let Some(text) = card.get(i) {
            write!(out, "{gap}{text}")?;
        }
        writeln!(out)?;
    }
    writeln!(out)?;
    out.flush()
}

fn welcome_card_lines() -> Vec<String> {
    let version = env!("CARGO_PKG_VERSION");
    let inner_w = 36usize;
    let rule = "─".repeat(inner_w);

    let row = |content: String, visible_len: usize| {
        let pad = " ".repeat(inner_w.saturating_sub(visible_len));
        format!(
            "{}│{}{}{}{}{}│{}",
            fg(CYAN),
            bg(CARD_BG),
            reset_fg_keep_bg(),
            content,
            pad,
            fg(CYAN),
            reset()
        )
    };

    let top = format!("{}╭{}╮{}", fg(CYAN), rule, reset());
    let bottom = format!("{}╰{}╯{}", fg(CYAN), rule, reset());
    let divider_fill = format!("{}{}", fg((0x2a, 0x33, 0x3c)), "─".repeat(inner_w));
    let divider = format!(
        "{}│{}{}{}│{}",
        fg(CYAN),
        bg(CARD_BG),
        divider_fill,
        fg(CYAN),
        reset()
    );

    let title = row(
        format!("{}Shrimp{}SQL{}", fg(WHITE), fg(ORANGE), reset_fg_keep_bg()),
        "ShrimpSQL".chars().count(),
    );
    let welcome = row(
        format!(
            "{}●  Welcome to ShrimpSQL!{}",
            fg(GREEN),
            reset_fg_keep_bg()
        ),
        "●  Welcome to ShrimpSQL!".chars().count(),
    );
    let engine = row(
        format!(
            "{}Database Engine v{}{}",
            fg(WHITE),
            version,
            reset_fg_keep_bg()
        ),
        format!("Database Engine v{version}").chars().count(),
    );
    let rust_line = row(
        format!("{}Built with Rust{}", fg(WHITE), reset_fg_keep_bg()),
        "Built with Rust".chars().count(),
    );
    let help = row(
        format!("{}Type 'help' for commands{}", fg(DIM), reset_fg_keep_bg()),
        "Type 'help' for commands".chars().count(),
    );
    let blank = row(String::new(), 0);

    vec![
        String::new(),
        top,
        title,
        divider,
        blank.clone(),
        welcome,
        blank.clone(),
        engine,
        rust_line,
        blank,
        help,
        bottom,
    ]
}

fn print_text_banner(out: &mut impl Write) -> io::Result<()> {
    writeln!(out, "+--------------------------------------+")?;
    writeln!(out, "|  ShrimpSQL                           |")?;
    writeln!(out, "|--------------------------------------|")?;
    writeln!(out, "|  Welcome to ShrimpSQL!               |")?;
    writeln!(
        out,
        "|  Database Engine v{:<18}|",
        env!("CARGO_PKG_VERSION")
    )?;
    writeln!(out, "|  Built with Rust                     |")?;
    writeln!(out, "+--------------------------------------+")?;
    out.flush()
}

fn render_mascot_lines(img: &DynamicImage, cols: u32) -> Vec<String> {
    let rgba = img.to_rgba8();
    let pixels = pixelate(&rgba, cols);
    let (w, h) = pixels.dimensions();
    let mut lines = Vec::with_capacity((h / 2 + 1) as usize);
    let mut y = 0u32;
    while y < h {
        let mut line = String::with_capacity((w * 24) as usize);
        for x in 0..w {
            let top = pixels.get_pixel(x, y).0;
            let bot = if y + 1 < h {
                pixels.get_pixel(x, y + 1).0
            } else {
                [0, 0, 0, 0]
            };
            line.push_str(&cell(top, bot));
        }
        lines.push(line);
        y += 2;
    }
    trim_blank_edges(&mut lines);
    lines
}

fn trim_blank_edges(lines: &mut Vec<String>) {
    while lines
        .first()
        .is_some_and(|l| !l.chars().any(|c| "▀▄█".contains(c)))
    {
        lines.remove(0);
    }
    while lines
        .last()
        .is_some_and(|l| !l.chars().any(|c| "▀▄█".contains(c)))
    {
        lines.pop();
    }
}

fn pixelate(img: &RgbaImage, cols: u32) -> RgbaImage {
    let (ow, oh) = img.dimensions();
    if ow == 0 || oh == 0 || cols == 0 {
        return RgbaImage::new(1, 2);
    }
    let mut rows = ((oh as f64) * (cols as f64) / (ow as f64)).round() as u32;
    rows = rows.max(2);
    if rows % 2 == 1 {
        rows += 1;
    }

    let mut out = RgbaImage::new(cols, rows);
    for y in 0..rows {
        for x in 0..cols {
            let x0 = x * ow / cols;
            let x1 = ((x + 1) * ow / cols).max(x0 + 1).min(ow);
            let y0 = y * oh / rows;
            let y1 = ((y + 1) * oh / rows).max(y0 + 1).min(oh);
            out.put_pixel(x, y, sample_block(img, x0, x1, y0, y1));
        }
    }
    out
}

fn sample_block(img: &RgbaImage, x0: u32, x1: u32, y0: u32, y1: u32) -> Rgba<u8> {
    let mut sum_r = 0u64;
    let mut sum_g = 0u64;
    let mut sum_b = 0u64;
    let mut solid = 0u64;
    let mut total = 0u64;
    let mut best_glint: Option<[u8; 4]> = None;
    let mut best_glint_score = 0i32;

    for y in y0..y1 {
        for x in x0..x1 {
            let p = img.get_pixel(x, y).0;
            total += 1;
            if p[3] < ALPHA_CUTOFF || is_backdrop(p) {
                continue;
            }
            sum_r += u64::from(p[0]);
            sum_g += u64::from(p[1]);
            sum_b += u64::from(p[2]);
            solid += 1;

            if let Some(score) = cyan_glint_score(p) {
                if score > best_glint_score {
                    best_glint_score = score;
                    best_glint = Some(p);
                }
            }
        }
    }

    if solid == 0 || solid * 2 < total {
        return Rgba([0, 0, 0, 0]);
    }

    if let Some(p) = best_glint {
        return Rgba([p[0], p[1], p[2], 255]);
    }

    Rgba([
        (sum_r / solid) as u8,
        (sum_g / solid) as u8,
        (sum_b / solid) as u8,
        255,
    ])
}

fn cyan_glint_score(p: [u8; 4]) -> Option<i32> {
    let [r, g, b, _] = p;
    let r16 = u16::from(r);
    let g16 = u16::from(g);
    let b16 = u16::from(b);
    if b > 110 && b16 > r16 + 25 && g16 + 30 >= r16 {
        Some(i32::from(b) - i32::from(r))
    } else {
        None
    }
}

fn is_backdrop(p: [u8; 4]) -> bool {
    p[0] < 18 && p[1] < 18 && p[2] < 22
}

fn cell(top: [u8; 4], bot: [u8; 4]) -> String {
    let t = visible(top);
    let b = visible(bot);
    match (t, b) {
        (None, None) => " ".to_string(),
        (Some(trgb), None) => format!("{}▀{}", fg(trgb), reset()),
        (None, Some(brgb)) => format!("{}▄{}", fg(brgb), reset()),
        (Some(trgb), Some(brgb)) => {
            if color_close(trgb, brgb) {
                format!("{}█{}", fg(trgb), reset())
            } else {
                format!("{}{}▀{}", fg(trgb), bg(brgb), reset())
            }
        }
    }
}

fn color_close(a: (u8, u8, u8), b: (u8, u8, u8)) -> bool {
    let dr = i32::from(a.0) - i32::from(b.0);
    let dg = i32::from(a.1) - i32::from(b.1);
    let db = i32::from(a.2) - i32::from(b.2);
    dr * dr + dg * dg + db * db < 48 * 48
}

fn visible(px: [u8; 4]) -> Option<(u8, u8, u8)> {
    let [r, g, b, a] = px;
    if a < ALPHA_CUTOFF || is_backdrop(px) {
        return None;
    }
    Some((r, g, b))
}

fn fg((r, g, b): (u8, u8, u8)) -> String {
    format!("\x1b[38;2;{r};{g};{b}m")
}

fn bg((r, g, b): (u8, u8, u8)) -> String {
    format!("\x1b[48;2;{r};{g};{b}m")
}

fn reset() -> &'static str {
    "\x1b[0m"
}

fn reset_fg_keep_bg() -> &'static str {
    "\x1b[39m"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_banner_has_card_copy() {
        let mut buf = Vec::new();
        print_text_banner(&mut buf).unwrap();
        let s = String::from_utf8(buf).unwrap();
        assert!(s.contains("Welcome to ShrimpSQL!"));
        assert!(s.contains("Database Engine"));
        assert!(s.contains("Built with Rust"));
    }

    #[test]
    fn mascot_lines_have_fixed_cell_width() {
        let img = image::load_from_memory(MASCOT_PNG).unwrap();
        let lines = render_mascot_lines(&img, 40);
        assert!(!lines.is_empty());
        for line in &lines {
            let cells = line.chars().filter(|c| "▀▄█ ".contains(*c)).count();
            assert_eq!(cells, 40);
        }
    }

    #[test]
    fn rich_banner_shows_card_fields() {
        let mut buf = Vec::new();
        print_rich_banner(&mut buf).unwrap();
        let s = String::from_utf8(buf).unwrap();
        assert!(s.contains('▀') || s.contains('▄') || s.contains('█'));
        assert!(s.contains("Welcome to ShrimpSQL!"));
        assert!(s.contains("Database Engine v"));
        assert!(s.contains("Built with Rust"));
        assert!(s.contains('╭') && s.contains('╰'));
    }

    #[test]
    fn mascot_bytes_decode() {
        let img = image::load_from_memory(MASCOT_PNG).expect("png");
        assert!(img.width() > 0 && img.height() > 0);
    }
}
