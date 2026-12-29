//! Kommandozeile: `einbahn-cli status` oder `einbahn-cli <Magnet|Datei.torrent> <Zielordner> [DHT-Knoten …] [nur=0,3]`
//! `nur=` lädt nur die Dateien an diesen Positionen.
use anyhow::{Context, Result, bail};
use einbahn::engine::{Engine, human};
use einbahn::meta::Source;
use einbahn::torrent::Phase;
use einbahn::vpn;
use std::path::PathBuf;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args == ["status"] {
        let Some(i) = vpn::detect() else {
            println!("Kein VPN aktiv. Einbahn würde jetzt nichts laden.");
            return Ok(());
        };
        vpn::self_test(&i)?;
        println!("VPN aktiv über {} ({}), feste Bindung funktioniert.", i.name, i.ip);
        return Ok(());
    }
    let [src, dir, nodes @ ..] = args.as_slice() else { bail!("Aufruf: einbahn-cli status | <Magnet|Datei> <Zielordner>") };
    let dir = std::path::absolute(dir)?;
    let (only, nodes): (Vec<_>, Vec<_>) = nodes.iter().partition(|a| a.starts_with("nur="));
    let nodes = nodes.iter().map(|n| n.parse()).collect::<Result<_, _>>()?;
    let e = Engine::start(dir.join(".einbahn"), dir.clone(), nodes)?;
    if e.rows().is_empty() {
        if let Some(only) = only.first() {
            let keep = only[4..].split(',').map(|n| n.parse()).collect::<Result<Vec<usize>, _>>()?;
            let s = Source::from_torrent(&std::fs::read(src)?)?;
            let n = s.meta.as_ref().map_or(0, |m| m.files.len());
            e.add(s, (0..n).filter(|i| !keep.contains(i)).collect())?
        } else if src.starts_with("magnet:") { e.add_magnet(src)? } else { e.add_file(&PathBuf::from(src))? }
    }
    loop {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let row = e.rows().pop().context("kein Torrent")?;
        println!(
            "{:?} {} von {} · {}/s · {} Teilnehmer · IP {} · Inhalte hochgeladen 0 B · Steuerdaten {}",
            row.phase, human(row.have), human(row.total), human(row.speed), row.peers,
            e.exit().map_or("?".into(), |x| format!("{} {}", x.ip, x.country.unwrap_or_default())), human(row.torrent.control_sent.load(Relaxed))
        );
        match row.phase {
            Phase::Done => {
                tokio::time::sleep(Duration::from_secs(2)).await; // Abmeldung beim Tracker
                e.save();
                return Ok(());
            }
            Phase::Error(m) => bail!(m),
            _ => {}
        }
    }
}
