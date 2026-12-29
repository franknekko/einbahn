//! Peer-Protokoll. `Out` ist die vollständige Liste dessen, was an andere Teilnehmer gesendet werden kann.
use crate::bencode::{self, Value};
use anyhow::{Result, bail, ensure};
use tokio::io::{AsyncRead, AsyncReadExt};

pub const BLOCK: u32 = 16 * 1024;
pub const EXT_PEX: u8 = 1;
pub const EXT_META: u8 = 2;

/// Absichtlich ohne `Piece`, `Bitfield`, `Have` und `Unchoke`: Inhalte zu senden ist nicht darstellbar,
/// und wir bieten auch nie etwas an.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Out {
    KeepAlive,
    Interested,
    Request { piece: u32, begin: u32, len: u32 },
    ExtHandshake,
    MetaRequest { ext_id: u8, piece: u32 },
}

impl Out {
    pub fn encode(self) -> Vec<u8> {
        let body = match self {
            Out::KeepAlive => vec![],
            Out::Interested => vec![2],
            Out::Request { piece, begin, len } => {
                let mut b = vec![6];
                for x in [piece, begin, len] {
                    b.extend(x.to_be_bytes());
                }
                b
            }
            Out::ExtHandshake => {
                let m = bencode::dict([("ut_metadata", Value::Int(EXT_META as i64)), ("ut_pex", Value::Int(EXT_PEX as i64))]);
                let mut b = vec![20, 0];
                b.extend(bencode::dict([("m", m)]).encode());
                b
            }
            Out::MetaRequest { ext_id, piece } => {
                let mut b = vec![20, ext_id];
                b.extend(bencode::dict([("msg_type", Value::Int(0)), ("piece", Value::Int(piece as i64))]).encode());
                b
            }
        };
        let mut out = (body.len() as u32).to_be_bytes().to_vec();
        out.extend(body);
        out
    }
}

#[derive(Debug)]
pub enum In {
    KeepAlive,
    Choke,
    Unchoke,
    Have(u32),
    Bitfield(Vec<u8>),
    Piece { piece: u32, begin: u32, data: Vec<u8> },
    Extended { id: u8, payload: Vec<u8> },
    /// Anfragen anderer nach Daten und alles Unbekannte: wird verworfen.
    Ignored,
}

pub fn handshake(info_hash: &[u8; 20], peer_id: &[u8; 20]) -> [u8; 68] {
    let mut h = [0u8; 68];
    h[0] = 19;
    h[1..20].copy_from_slice(b"BitTorrent protocol");
    h[25] = 0x10; // Erweiterungsprotokoll (für Magnet-Links)
    h[28..48].copy_from_slice(info_hash);
    h[48..].copy_from_slice(peer_id);
    h
}

pub async fn read_msg(r: &mut (impl AsyncRead + Unpin)) -> Result<In> {
    let len = r.read_u32().await? as usize;
    if len == 0 {
        return Ok(In::KeepAlive);
    }
    ensure!(len <= 2 << 20, "Nachricht zu groß");
    let mut b = vec![0; len];
    r.read_exact(&mut b).await?;
    let u32_at = |i: usize| u32::from_be_bytes(b[i..i + 4].try_into().unwrap());
    Ok(match b[0] {
        0 => In::Choke,
        1 => In::Unchoke,
        4 if len == 5 => In::Have(u32_at(1)),
        5 => In::Bitfield(b.split_off(1)),
        7 if len > 9 => In::Piece { piece: u32_at(1), begin: u32_at(5), data: b.split_off(9) },
        20 if len > 2 => In::Extended { id: b[1], payload: b.split_off(2) },
        4 | 7 | 20 => bail!("beschädigte Nachricht"),
        _ => In::Ignored,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nothing_we_can_send_is_an_offer_or_content() {
        // Neue Varianten lassen dieses match nicht mehr kompilieren: dann hier bewusst entscheiden.
        let all = [Out::KeepAlive, Out::Interested, Out::Request { piece: 1, begin: 0, len: BLOCK }, Out::ExtHandshake, Out::MetaRequest { ext_id: 3, piece: 0 }];
        for m in all {
            match m {
                Out::KeepAlive | Out::Interested | Out::Request { .. } | Out::ExtHandshake | Out::MetaRequest { .. } => {}
            }
            let e = m.encode();
            assert!(e.len() < 100);
            if let Some(id) = e.get(4) {
                // 1 Unchoke, 4 Have, 5 Bitfield, 7 Piece
                assert!(![1, 4, 5, 7].contains(id));
            }
        }
    }
}
