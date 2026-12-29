use crate::lang::t;
use crate::tf;
use anyhow::{Result, bail, ensure};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Int(i64),
    Bytes(Vec<u8>),
    List(Vec<Value>),
    Dict(BTreeMap<Vec<u8>, Value>),
}

impl Value {
    pub fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Dict(d) => d.get(key.as_bytes()),
            _ => None,
        }
    }
    pub fn int(&self) -> Option<i64> {
        if let Value::Int(i) = self { Some(*i) } else { None }
    }
    pub fn bytes(&self) -> Option<&[u8]> {
        if let Value::Bytes(b) = self { Some(b) } else { None }
    }
    pub fn list(&self) -> Option<&[Value]> {
        if let Value::List(l) = self { Some(l) } else { None }
    }
    pub fn text(&self) -> Option<String> {
        self.bytes().map(|b| String::from_utf8_lossy(b).into_owned())
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        self.write(&mut out);
        out
    }
    fn write(&self, out: &mut Vec<u8>) {
        match self {
            Value::Int(i) => out.extend(format!("i{i}e").bytes()),
            Value::Bytes(b) => put_bytes(out, b),
            Value::List(l) => {
                out.push(b'l');
                l.iter().for_each(|v| v.write(out));
                out.push(b'e');
            }
            Value::Dict(d) => {
                out.push(b'd');
                for (k, v) in d {
                    put_bytes(out, k);
                    v.write(out);
                }
                out.push(b'e');
            }
        }
    }
}

pub fn put_bytes(out: &mut Vec<u8>, b: &[u8]) {
    out.extend(format!("{}:", b.len()).bytes());
    out.extend(b);
}

pub fn dict<const N: usize>(items: [(&str, Value); N]) -> Value {
    Value::Dict(items.into_iter().map(|(k, v)| (k.as_bytes().to_vec(), v)).collect())
}
pub fn bytes(b: impl AsRef<[u8]>) -> Value {
    Value::Bytes(b.as_ref().to_vec())
}

/// Reads one value from the start and also returns the number of bytes read.
pub fn decode_prefix(data: &[u8]) -> Result<(Value, usize)> {
    let mut p = Parser { d: data, i: 0, info: None };
    let v = p.value(0)?;
    Ok((v, p.i))
}

/// Like `decode_prefix`, but returns the raw bytes of the top-level "info" dictionary (for the info hash).
pub fn decode_with_info(data: &[u8]) -> Result<(Value, Option<&[u8]>)> {
    let mut p = Parser { d: data, i: 0, info: None };
    let v = p.value(0)?;
    Ok((v, p.info.map(|(a, b)| &data[a..b])))
}

struct Parser<'a> {
    d: &'a [u8],
    i: usize,
    info: Option<(usize, usize)>,
}

impl Parser<'_> {
    fn peek(&self) -> Result<u8> {
        self.d.get(self.i).copied().ok_or_else(|| anyhow::anyhow!(t("Bencode endet zu früh", "bencode ends too early")))
    }
    fn until(&mut self, end: u8) -> Result<&str> {
        let rest = &self.d[self.i..];
        let n = rest.iter().take(24).position(|c| *c == end);
        let Some(n) = n else { bail!(t("ungültiges Bencode", "invalid bencode")) };
        self.i += n + 1;
        Ok(std::str::from_utf8(&rest[..n])?)
    }
    fn string(&mut self) -> Result<Vec<u8>> {
        let n: usize = self.until(b':')?.parse()?;
        ensure!(n <= self.d.len() - self.i, t("Bencode-String zu lang", "bencode string too long"));
        let s = self.d[self.i..self.i + n].to_vec();
        self.i += n;
        Ok(s)
    }
    fn value(&mut self, depth: usize) -> Result<Value> {
        ensure!(depth < 32, t("Bencode zu tief verschachtelt", "bencode nested too deeply"));
        Ok(match self.peek()? {
            b'i' => {
                self.i += 1;
                Value::Int(self.until(b'e')?.parse()?)
            }
            b'l' => {
                self.i += 1;
                let mut l = vec![];
                while self.peek()? != b'e' {
                    l.push(self.value(depth + 1)?);
                }
                self.i += 1;
                Value::List(l)
            }
            b'd' => {
                self.i += 1;
                let mut d = BTreeMap::new();
                while self.peek()? != b'e' {
                    let k = self.string()?;
                    let start = self.i;
                    let v = self.value(depth + 1)?;
                    if depth == 0 && k == b"info" {
                        self.info = Some((start, self.i));
                    }
                    d.insert(k, v);
                }
                self.i += 1;
                Value::Dict(d)
            }
            b'0'..=b'9' => Value::Bytes(self.string()?),
            c => bail!(tf!("unerwartetes Byte {c} im Bencode", "unexpected byte {c} in bencode")),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip_and_info_span() {
        let raw = b"d8:announce3:foo4:infod6:lengthi5e4:name1:aee";
        let (v, info) = decode_with_info(raw).unwrap();
        assert_eq!(v.encode(), raw);
        assert_eq!(info.unwrap(), b"d6:lengthi5e4:name1:ae");
    }
    #[test]
    fn rejects_garbage() {
        for bad in [&b"d3:foo"[..], b"i12", b"99999999999:a", b"5:abc", b"x", b""] {
            assert!(decode_prefix(bad).is_err());
        }
        assert!(decode_prefix(&b"l".repeat(100_000)).is_err());
    }
}
