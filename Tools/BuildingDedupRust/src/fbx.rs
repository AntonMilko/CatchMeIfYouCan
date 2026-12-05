//! Minimal read-only FBX 7.x binary geometry reader. Other data are skipped.
use anyhow::{Result, bail, ensure};
use flate2::read::ZlibDecoder;
use std::{collections::HashMap, fs, io::Read, path::Path};

#[derive(Debug)]
pub struct Geometry {
    pub vertices: Vec<[f64; 3]>,
    pub polygons: Vec<Vec<usize>>,
}
enum Property {
    Int(i64),
    Text(String),
    Floats(Vec<f64>),
    Ints(Vec<i64>),
    Other,
}
struct Reader {
    data: Vec<u8>,
    pos: usize,
    wide: bool,
}
impl Reader {
    fn bytes(&mut self, n: usize) -> Result<&[u8]> {
        let end = self
            .pos
            .checked_add(n)
            .ok_or_else(|| anyhow::anyhow!("FBX offset overflow"))?;
        ensure!(end <= self.data.len(), "Truncated FBX");
        let start = self.pos;
        self.pos = end;
        Ok(&self.data[start..end])
    }
    fn u8(&mut self) -> Result<u8> {
        Ok(self.bytes(1)?[0])
    }
    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.bytes(4)?.try_into()?))
    }
    fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_le_bytes(self.bytes(8)?.try_into()?))
    }
    fn property(&mut self) -> Result<Property> {
        let kind = self.u8()?;
        Ok(match kind {
            b'L' => Property::Int(self.u64()? as i64),
            b'I' => Property::Int(self.u32()? as i32 as i64),
            b'Y' => Property::Int(i16::from_le_bytes(self.bytes(2)?.try_into()?) as i64),
            b'C' => {
                self.bytes(1)?;
                Property::Other
            }
            b'F' => {
                self.bytes(4)?;
                Property::Other
            }
            b'D' => {
                self.bytes(8)?;
                Property::Other
            }
            b'S' | b'R' => {
                let n = self.u32()? as usize;
                let b = self.bytes(n)?;
                if kind == b'S' {
                    Property::Text(String::from_utf8_lossy(b).into_owned())
                } else {
                    Property::Other
                }
            }
            b'd' | b'f' | b'i' | b'l' | b'b' | b'c' => {
                let count = self.u32()? as usize;
                let encoding = self.u32()?;
                let size = self.u32()? as usize;
                let width = match kind {
                    b'd' | b'l' => 8,
                    b'f' | b'i' => 4,
                    _ => 1,
                };
                let expected = count
                    .checked_mul(width)
                    .ok_or_else(|| anyhow::anyhow!("Array overflow"))?;
                let input = self.bytes(size)?;
                let mut decoded = Vec::new();
                let raw = if encoding == 1 {
                    ZlibDecoder::new(input)
                        .take(expected as u64 + 1)
                        .read_to_end(&mut decoded)?;
                    decoded.as_slice()
                } else {
                    ensure!(encoding == 0, "Unknown FBX array encoding");
                    input
                };
                ensure!(raw.len() == expected, "Invalid FBX array length");
                match kind {
                    b'd' => Property::Floats(
                        raw.as_chunks::<8>()
                            .0
                            .iter()
                            .copied()
                            .map(f64::from_le_bytes)
                            .collect(),
                    ),
                    b'f' => Property::Floats(
                        raw.as_chunks::<4>()
                            .0
                            .iter()
                            .copied()
                            .map(|c| f32::from_le_bytes(c) as f64)
                            .collect(),
                    ),
                    b'i' => Property::Ints(
                        raw.as_chunks::<4>()
                            .0
                            .iter()
                            .copied()
                            .map(|c| i32::from_le_bytes(c) as i64)
                            .collect(),
                    ),
                    b'l' => Property::Ints(
                        raw.as_chunks::<8>()
                            .0
                            .iter()
                            .copied()
                            .map(i64::from_le_bytes)
                            .collect(),
                    ),
                    _ => Property::Other,
                }
            }
            _ => bail!("Unknown FBX property type: {}", kind),
        })
    }
    fn node(&mut self, depth: usize) -> Result<Option<Node>> {
        ensure!(depth < 32, "FBX nesting limit exceeded");
        let (end, count, _len) = if self.wide {
            (self.u64()?, self.u64()?, self.u64()?)
        } else {
            (self.u32()? as u64, self.u32()? as u64, self.u32()? as u64)
        };
        let namelen = self.u8()? as usize;
        if end == 0 {
            return Ok(None);
        }
        let end = usize::try_from(end)?;
        ensure!(
            end > self.pos && end <= self.data.len(),
            "Invalid FBX node boundary"
        );
        let name = String::from_utf8_lossy(self.bytes(namelen)?).into_owned();
        if !matches!(
            name.as_str(),
            "Objects" | "Geometry" | "Vertices" | "PolygonVertexIndex"
        ) {
            self.pos = end;
            return Ok(Some(Node {
                name,
                props: vec![],
                children: vec![],
            }));
        }
        let mut props = Vec::new();
        for _ in 0..count {
            props.push(self.property()?)
        }
        let mut children = Vec::new();
        while self.pos < end {
            match self.node(depth + 1)? {
                Some(n) => children.push(n),
                None => break,
            }
        }
        self.pos = end;
        Ok(Some(Node {
            name,
            props,
            children,
        }))
    }
}
struct Node {
    name: String,
    props: Vec<Property>,
    children: Vec<Node>,
}
pub fn read(path: &Path) -> Result<HashMap<i64, Geometry>> {
    let data = fs::read(path)?;
    ensure!(
        data.len() >= 27 && &data[..23] == b"Kaydara FBX Binary  \0\x1a\0",
        "Only binary FBX is supported"
    );
    let version = u32::from_le_bytes(data[23..27].try_into()?);
    let mut reader = Reader {
        data,
        pos: 27,
        wide: version >= 7500,
    };
    let mut output = HashMap::new();
    while let Some(root) = reader.node(0)? {
        if root.name != "Objects" {
            continue;
        }
        for node in root.children {
            if node.name != "Geometry" {
                continue;
            }
            let id = match node.props.first() {
                Some(Property::Int(id)) => *id,
                _ => bail!("Geometry without ID"),
            };
            if !matches!(node.props.get(2),Some(Property::Text(t)) if t=="Mesh") {
                continue;
            }
            let (mut vertices, mut flat) = (Vec::new(), Vec::new());
            for mut child in node.children {
                if child.props.is_empty() {
                    continue;
                }
                match (child.name.as_str(), child.props.remove(0)) {
                    ("Vertices", Property::Floats(values)) => {
                        ensure!(values.len() % 3 == 0, "Invalid vertex array");
                        vertices = values.as_chunks::<3>().0.to_vec();
                    }
                    ("PolygonVertexIndex", Property::Ints(values)) => flat = values,
                    _ => {}
                }
            }
            output.insert(
                id,
                Geometry {
                    polygons: decode_polygons(&flat, vertices.len())?,
                    vertices,
                },
            );
        }
        break;
    }
    Ok(output)
}
pub fn decode_polygons(flat: &[i64], n: usize) -> Result<Vec<Vec<usize>>> {
    let (mut polygons, mut face) = (Vec::new(), Vec::new());
    for &value in flat {
        let index = if value < 0 {
            value
                .checked_neg()
                .and_then(|v| v.checked_sub(1))
                .ok_or_else(|| anyhow::anyhow!("Index overflow"))?
        } else {
            value
        };
        ensure!(
            index >= 0 && (index as usize) < n,
            "FBX polygon index out of range"
        );
        face.push(index as usize);
        if value < 0 {
            polygons.push(std::mem::take(&mut face))
        }
    }
    ensure!(face.is_empty(), "Unterminated FBX polygon");
    Ok(polygons)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn negative_end_markers() {
        assert_eq!(
            decode_polygons(&[0, 1, -3, 2, 3, -1], 4).unwrap(),
            vec![vec![0, 1, 2], vec![2, 3, 0]]
        );
    }
    #[test]
    fn reject_bad_indices() {
        assert!(decode_polygons(&[0, 1, -8], 4).is_err());
        assert!(decode_polygons(&[0, 1, 2], 4).is_err());
    }
}
