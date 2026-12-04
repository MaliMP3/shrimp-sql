use std::io::{self, Write};
use std::path::PathBuf;
use std::thread;
use std::time::Duration;

use shrimp_sql::error::{Error, Result};
use shrimp_sql::shell::{Shell, ShellEvent};

const TYPE_DELAY: Duration = Duration::from_millis(48);
const STEP_HOLD: Duration = Duration::from_secs(4);
const COUNTDOWN_SECS: u32 = 5;

const DEMO_DB: &str = "./data/demo_video.db";

fn demo_steps() -> &'static [&'static [&'static str]] {
    &[
        &["CONNECT ./data/demo_video.db"],
        &[
            "HATCH TABLE oceano (",
            "  id INTEGER NOT NULL,",
            "  nome STRING NOT NULL,",
            "  tamanho_cm FLOAT NULL,",
            "  tipo_agua STRING NOT NULL",
            ");",
        ],
        &[
            "ADD INTO oceano (id, nome, tamanho_cm, tipo_agua) VALUES",
            "  (1, 'camarao-sete-barbas', 18.0, 'salgada'),",
            "  (2, 'camarao-pistola', 5.5, 'salgada'),",
            "  (3, 'camarao-rosa', 14.0, 'salgada'),",
            "  (4, 'camarao-de-agua-doce', 12.5, 'doce'),",
            "  (5, 'camarao-fantasma', 4.0, 'doce');",
        ],
        &["BRINGME * FROM oceano;"],
        &["BRINGME nome, tipo_agua FROM oceano WHERE id = 2;"],
        &["BRINGME nome FROM oceano WHERE tamanho_cm > 10;"],
        &["BRINGME nome FROM oceano WHERE tipo_agua = 'doce';"],
        &[
            "BRINGME nome, tamanho_cm",
            "FROM oceano",
            "SORT BY tamanho_cm DESC",
            "LIMIT 2;",
        ],
        &[
            "HATCH TABLE aquario (",
            "  id INTEGER NOT NULL,",
            "  nome STRING NOT NULL,",
            "  tamanho_cm FLOAT NULL,",
            "  ph_ideal FLOAT NOT NULL,",
            "  oceano_id INTEGER NULL",
            ");",
        ],
        &[
            "ADD INTO aquario (id, nome, tamanho_cm, ph_ideal, oceano_id) VALUES",
            "  (1, 'camarao-cristal', 3.0, 6.5, 5),",
            "  (2, 'camarao-cereja', 2.5, 7.0, 4),",
            "  (3, 'camarao-azul', 3.5, 6.8, 5),",
            "  (4, 'camarao-tigre', 4.0, 7.2, NULL);",
        ],
        &["BRINGME * FROM aquario;"],
        &["BRINGME nome, ph_ideal FROM aquario WHERE ph_ideal < 7;"],
        &[
            "BRINGME aquario.nome, oceano.nome, oceano.tipo_agua",
            "FROM aquario",
            "GLUE WITH oceano",
            "  ON aquario.oceano_id = oceano.id;",
        ],
        &[
            "BRINGME aquario.nome, oceano.nome",
            "FROM aquario",
            "LEFT GLUE WITH oceano",
            "  ON aquario.oceano_id = oceano.id;",
        ],
        &[
            "BRINGME aquario.nome AS no_aquario, oceano.nome AS no_oceano",
            "FROM aquario",
            "GLUE WITH oceano",
            "  ON aquario.oceano_id = oceano.id",
            "WHERE oceano.tipo_agua = 'doce';",
        ],
        &[
            "BRINGME tipo_agua, COUNT(*) AS quantidade",
            "FROM oceano",
            "GROUP BY tipo_agua",
            "HAVING COUNT(*) > 1;",
        ],
        &["UPDATE oceano SET tamanho_cm = 6.0 WHERE nome = 'camarao-pistola';"],
        &["BRINGME nome, tamanho_cm FROM oceano WHERE nome = 'camarao-pistola';"],
        &["FISH OUT aquario WHERE nome = 'camarao-tigre';"],
        &["BRINGME COUNT(*) FROM aquario;"],
        &[
            "HATCH TABLE rascunho (",
            "  id INTEGER NOT NULL,",
            "  nota STRING NOT NULL",
            ");",
        ],
        &["ADD INTO rascunho (id, nota) VALUES (1, 'temporario');"],
        &["SINK TABLE rascunho;"],
        &["TABLES"],
    ]
}

pub fn run_gravar() -> Result<()> {
    let mut out = io::stdout();
    prepare_demo_db()?;

    clear_screen(&mut out)?;
    writeln!(out, "ShrimpSQL — modo gravação")?;
    writeln!(out, "Base limpa: {DEMO_DB}")?;
    writeln!(out)?;
    out.flush()?;

    for n in (1..=COUNTDOWN_SECS).rev() {
        write!(out, "\rComeça em {n}…   ")?;
        out.flush()?;
        thread::sleep(Duration::from_secs(1));
    }
    writeln!(out, "\rComeça agora!     ")?;
    out.flush()?;
    thread::sleep(Duration::from_millis(600));

    let steps = demo_steps();
    let mut shell = Shell::new();
    for (i, lines) in steps.iter().enumerate() {
        clear_screen(&mut out)?;
        writeln!(out, "passo {}/{}", i + 1, steps.len())?;
        writeln!(out)?;

        for (line_i, line) in lines.iter().enumerate() {
            let prompt = if line_i == 0 {
                if shell.has_database() {
                    "shrimp> "
                } else {
                    "shrimp (no db)> "
                }
            } else {
                "...> "
            };
            write!(out, "{prompt}")?;
            out.flush()?;
            type_line(&mut out, line)?;
            writeln!(out)?;
            out.flush()?;

            match shell.feed_line(line, &mut out)? {
                ShellEvent::Continue => {}
                ShellEvent::Exit => {
                    clear_screen(&mut out)?;
                    crate::banner::print_welcome(&mut out).map_err(Error::from)?;
                    writeln!(out, "Demo terminada. Obrigado!")?;
                    out.flush()?;
                    let _ = shell.close_database(&mut out);
                    return Ok(());
                }
            }
            if line_i + 1 < lines.len() {
                thread::sleep(Duration::from_millis(220));
            }
        }

        out.flush()?;
        thread::sleep(STEP_HOLD);
    }

    clear_screen(&mut out)?;
    crate::banner::print_welcome(&mut out).map_err(Error::from)?;
    writeln!(out, "Demo terminada. Obrigado!")?;
    out.flush()?;
    let _ = shell.close_database(&mut out);
    Ok(())
}

fn prepare_demo_db() -> Result<()> {
    let path = PathBuf::from(DEMO_DB);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if path.exists() {
        std::fs::remove_file(&path)?;
    }
    Ok(())
}

fn clear_screen(out: &mut impl Write) -> Result<()> {
    write!(out, "\u{001b}[2J\u{001b}[H")?;
    out.flush()?;
    Ok(())
}

fn type_line(out: &mut impl Write, text: &str) -> Result<()> {
    for ch in text.chars() {
        write!(out, "{ch}")?;
        out.flush()?;
        thread::sleep(TYPE_DELAY);
    }
    Ok(())
}
