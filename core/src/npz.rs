/* BLOCK_HEADER_BEGIN =======================================================================
File    : npz.rs
Updated : 2026-12-30

# Description
Reading and writing .npz files: arrays stored without compression, readable by numpy.

# Notes and constraints
Writing the same arrays gives the same bytes: the dates in the archive are fixed.
========================================================================= BLOCK_HEADER_END */

use std::collections::HashSet;

const NPY_MAGIC: &[u8] = b"\x93NUMPY\x01\x00";

// ============================================================
/// The values of an array in one of the kinds numpy knows.
// ============================================================
#[derive(Clone, PartialEq, Debug)]
pub enum Data {
    /// `<f8`
    F64(Vec<f64>),
    /// `<f4`
    F32(Vec<f32>),
    /// `<i8`
    I64(Vec<i64>),
    /// `<i4`
    I32(Vec<i32>),
    /// `<u4`
    U32(Vec<u32>),
    /// `<u2`
    U16(Vec<u16>),
    /// `|u1`
    U8(Vec<u8>),
    /// `|b1`
    Bool(Vec<bool>),
}

// ================================================================================
/// One array: how long each of its axes is, and its values row by row.
// ================================================================================
#[derive(Clone, PartialEq, Debug)]
pub struct Array {
    // ------------------------------------------------------------
    /// The length of each axis.
    // ------------------------------------------------------------
    pub shape: Vec<usize>,

    // ------------------------------------------------------------
    /// All values in row order.
    // ------------------------------------------------------------
    pub data: Data,
}

impl Data {
    fn kind(&self) -> &'static str {
        match self {
            Data::F64(_) => "<f8",
            Data::F32(_) => "<f4",
            Data::I64(_) => "<i8",
            Data::I32(_) => "<i4",
            Data::U32(_) => "<u4",
            Data::U16(_) => "<u2",
            Data::U8(_) => "|u1",
            Data::Bool(_) => "|b1",
        }
    }

    // ------------------------------------------------------------
    /// How many values there are.
    // ------------------------------------------------------------
    pub fn len(&self) -> usize {
        match self {
            Data::F64(values) => values.len(),
            Data::F32(values) => values.len(),
            Data::I64(values) => values.len(),
            Data::I32(values) => values.len(),
            Data::U32(values) => values.len(),
            Data::U16(values) => values.len(),
            Data::U8(values) => values.len(),
            Data::Bool(values) => values.len(),
        }
    }

    // ------------------------------------------------------------
    /// Whether there are no values.
    // ------------------------------------------------------------
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn bytes(&self) -> Vec<u8> {
        match self {
            Data::F64(values) => values.iter().flat_map(|x| x.to_le_bytes()).collect(),
            Data::F32(values) => values.iter().flat_map(|x| x.to_le_bytes()).collect(),
            Data::I64(values) => values.iter().flat_map(|x| x.to_le_bytes()).collect(),
            Data::I32(values) => values.iter().flat_map(|x| x.to_le_bytes()).collect(),
            Data::U32(values) => values.iter().flat_map(|x| x.to_le_bytes()).collect(),
            Data::U16(values) => values.iter().flat_map(|x| x.to_le_bytes()).collect(),
            Data::U8(values) => values.clone(),
            Data::Bool(values) => values.iter().map(|&x| u8::from(x)).collect(),
        }
    }

    fn parse(kind: &str, bytes: &[u8]) -> Option<Data> {
        fn each<const N: usize, T>(bytes: &[u8], one: fn([u8; N]) -> T) -> Vec<T> {
            bytes
                .as_chunks::<N>()
                .0
                .iter()
                .map(|&chunk| one(chunk))
                .collect()
        }

        Some(match kind {
            "<f8" => Data::F64(each(bytes, f64::from_le_bytes)),
            "<f4" => Data::F32(each(bytes, f32::from_le_bytes)),
            "<i8" => Data::I64(each(bytes, i64::from_le_bytes)),
            "<i4" => Data::I32(each(bytes, i32::from_le_bytes)),
            "<u4" => Data::U32(each(bytes, u32::from_le_bytes)),
            "<u2" => Data::U16(each(bytes, u16::from_le_bytes)),
            "|u1" => Data::U8(bytes.to_vec()),
            "|b1" => Data::Bool(bytes.iter().map(|&x| x != 0).collect()),
            _ => return None,
        })
    }

    fn integers(&self) -> Option<Vec<i64>> {
        Some(match self {
            Data::I64(values) => values.clone(),
            Data::I32(values) => values.iter().map(|&x| x.into()).collect(),
            Data::U32(values) => values.iter().map(|&x| x.into()).collect(),
            Data::U16(values) => values.iter().map(|&x| x.into()).collect(),
            Data::U8(values) => values.iter().map(|&x| x.into()).collect(),
            _ => return None,
        })
    }
}

impl Array {
    // region: construction

    // ------------------------------------------------------------
    /// An array of one axis.
    // ------------------------------------------------------------
    pub fn flat(data: Data) -> Array {
        Array {
            shape: vec![data.len()],
            data,
        }
    }

    // ----------------------------------------------------------------------
    /// An array of rows of `width` values; `data` holds whole rows.
    // ----------------------------------------------------------------------
    pub fn rows(width: usize, data: Data) -> Array {
        Array {
            shape: vec![data.len() / width.max(1), width],
            data,
        }
    }

    // endregion: construction

    // region: reading values

    // Arrays made by other programs often have another kind of number, so each way of reading takes every kind that
    // holds the same values.

    // ------------------------------------------------------------
    /// The values as f64, from any float kind.
    // ------------------------------------------------------------
    pub fn to_f64(&self) -> Option<Vec<f64>> {
        match &self.data {
            Data::F64(values) => Some(values.clone()),
            Data::F32(values) => Some(values.iter().map(|&x| x.into()).collect()),
            _ => None,
        }
    }

    // ------------------------------------------------------------
    /// The values as f32, from any float kind.
    // ------------------------------------------------------------
    pub fn to_f32(&self) -> Option<Vec<f32>> {
        match &self.data {
            Data::F32(values) => Some(values.clone()),
            Data::F64(values) => Some(values.iter().map(|&x| x as f32).collect()),
            _ => None,
        }
    }

    // ----------------------------------------------------------------------
    /// The values as whole numbers of the wanted kind, when all fit.
    // ----------------------------------------------------------------------
    pub fn to_integers<T: TryFrom<i64>>(&self) -> Option<Vec<T>> {
        self.data
            .integers()?
            .into_iter()
            .map(|x| T::try_from(x).ok())
            .collect()
    }

    // ------------------------------------------------------------
    /// The values as switches.
    // ------------------------------------------------------------
    pub fn to_bool(&self) -> Option<Vec<bool>> {
        match &self.data {
            Data::Bool(values) => Some(values.clone()),
            _ => None,
        }
    }

    // endregion: reading values

    // region: npy

    fn write(&self) -> Vec<u8> {
        let shape = match self.shape.as_slice() {
            [one] => format!("{one},"),
            shape => shape
                .iter()
                .map(usize::to_string)
                .collect::<Vec<_>>()
                .join(", "),
        };
        let kind = self.data.kind();
        let mut header =
            format!("{{'descr': '{kind}', 'fortran_order': False, 'shape': ({shape}), }}");
        while !(NPY_MAGIC.len() + 2 + header.len() + 1).is_multiple_of(64) {
            header.push(' ');
        }
        header.push('\n');

        let mut out = NPY_MAGIC.to_vec();
        out.extend((header.len() as u16).to_le_bytes());
        out.extend(header.as_bytes());
        out.extend(self.data.bytes());
        out
    }

    fn parse(bytes: &[u8]) -> Option<Array> {
        let start = 10 + number(bytes, 8, 2)?;
        let header = std::str::from_utf8(bytes.get(10..start)?).ok()?;
        if !bytes.starts_with(NPY_MAGIC) || header.contains("'fortran_order': True") {
            return None;
        }

        let kind = header.split("'descr': '").nth(1)?.split('\'').next()?;
        let shape = header.split("'shape': (").nth(1)?.split(')').next()?;
        let shape: Vec<usize> = shape
            .split(',')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .map(|part| part.parse().ok())
            .collect::<Option<_>>()?;
        let count = shape
            .iter()
            .try_fold(1usize, |all, &one| all.checked_mul(one))?;
        let body = &bytes[start..];
        let data = Data::parse(kind, body)?;
        let whole = body.len() == data.bytes().len() && data.len() == count;
        whole.then_some(Array { shape, data })
    }

    // endregion: npy
}

fn number(bytes: &[u8], at: usize, size: usize) -> Option<usize> {
    Some(
        bytes
            .get(at..at.checked_add(size)?)?
            .iter()
            .rev()
            .fold(0, |sum, &b| sum << 8 | b as usize),
    )
}

// --------------------------------------------------------------------------------
/// The bytes of an .npz that holds the arrays under their names, in the
/// given order.
// --------------------------------------------------------------------------------
pub fn write(arrays: &[(String, Array)]) -> Result<Vec<u8>, String> {
    let (mut out, mut list) = (Vec::new(), Vec::new());
    let mut largest = 0;
    for (name, array) in arrays {
        let file = format!("{name}.npy");
        let data = array.write();
        let (start, size) = (out.len() as u32, data.len() as u32);
        let mut common = vec![20, 0, 0, 0, 0, 0, 0, 0, 0x21, 0]; // version, flags, stored, 1980-01-01
        // Bit 11 of the flags says that the name is UTF-8; without it Python reads it as an old code page.
        if !file.is_ascii() {
            common[3] = 0x08;
        }
        for value in [crc32fast::hash(&data), size, size] {
            common.extend(value.to_le_bytes());
        }
        common.extend((file.len() as u16).to_le_bytes());
        common.extend([0, 0]);

        out.extend(b"PK\x03\x04");
        out.extend(&common);
        out.extend(file.as_bytes());
        out.extend(&data);
        list.extend(b"PK\x01\x02\x14\x00");
        list.extend(&common);
        list.extend([0; 10]);
        list.extend(start.to_le_bytes());
        list.extend(file.as_bytes());
        largest = largest.max(file.len());
    }

    // What the numbers of the format can count to.
    let fits = out.len() + list.len() <= u32::MAX as usize;
    if !fits || arrays.len() > u16::MAX as usize || largest > u16::MAX as usize {
        return Err("the arrays are too many or too large for one .npz file (4 GB)".into());
    }

    let (start, count) = (out.len() as u32, (arrays.len() as u16).to_le_bytes());
    out.extend(&list);
    out.extend(b"PK\x05\x06\0\0\0\0");
    out.extend(count);
    out.extend(count);
    out.extend((list.len() as u32).to_le_bytes());
    out.extend(start.to_le_bytes());
    out.extend([0, 0]);
    Ok(out)
}

// ------------------------------------------------------------
/// The arrays of an .npz in the order they were stored.
///
/// Compressed archives are refused; numpy's `savez` writes plain ones.
// ------------------------------------------------------------
pub fn read(bytes: &[u8]) -> Result<Vec<(String, Array)>, String> {
    parse(bytes).ok_or_else(|| "not an archive of plain arrays (compressed or damaged)".into())
}

fn parse(bytes: &[u8]) -> Option<Vec<(String, Array)>> {
    let end = (0..bytes.len().saturating_sub(21))
        .rev()
        .find(|&i| bytes[i..].starts_with(b"PK\x05\x06"))?;
    let mut at = number(bytes, end + 16, 4)?;
    let mut arrays = Vec::new();
    let (mut names, mut total) = (HashSet::new(), 0usize);

    for _ in 0..number(bytes, end + 10, 2)? {
        let (stored, size) = (number(bytes, at + 10, 2)? == 0, number(bytes, at + 24, 4)?);
        let check = number(bytes, at + 16, 4)?;
        let name_size = number(bytes, at + 28, 2)?;
        let local = number(bytes, at + 42, 4)?;
        if !bytes.get(at..)?.starts_with(b"PK\x01\x02") || !stored {
            return None;
        }

        let name = std::str::from_utf8(bytes.get(at + 46..at + 46 + name_size)?).ok()?;
        let start = local + 30 + number(bytes, local + 26, 2)? + number(bytes, local + 28, 2)?;
        let data = bytes.get(start..start.checked_add(size)?)?;
        // Entries that share their bytes would make a small file into any amount of memory.
        total = total.checked_add(size)?;
        if total > bytes.len() || !names.insert(name) || crc32fast::hash(data) as usize != check {
            return None;
        }

        arrays.push((name.strip_suffix(".npy")?.to_string(), Array::parse(data)?));
        at += 46 + name_size + number(bytes, at + 30, 2)? + number(bytes, at + 32, 2)?;
    }
    Some(arrays)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_comes_back_as_it_was() {
        let arrays = vec![
            (
                "co".to_string(),
                Array::rows(3, Data::F64(vec![0.0, -0.0, 1.5, 1e-300, 2.0, 3.0])),
            ),
            (
                "uv_0".to_string(),
                Array::rows(2, Data::F32(vec![0.25, 0.75])),
            ),
            ("a".to_string(), Array::flat(Data::I64(vec![-1, 7]))),
            ("b".to_string(), Array::flat(Data::I32(vec![-2]))),
            ("c".to_string(), Array::flat(Data::U32(vec![4_000_000_000]))),
            ("d".to_string(), Array::flat(Data::U16(vec![65535]))),
            ("e".to_string(), Array::flat(Data::U8(vec![0, 255]))),
            ("f".to_string(), Array::flat(Data::Bool(vec![true, false]))),
            ("empty".to_string(), Array::rows(3, Data::F64(Vec::new()))),
        ];
        let bytes = write(&arrays).unwrap();
        assert_eq!(read(&bytes).unwrap(), arrays);
        assert_eq!(write(&arrays).unwrap(), bytes);
    }

    #[test]
    fn names_that_are_not_ascii_are_marked_as_utf_8() {
        let one = |name: &str| write(&[(name.into(), Array::flat(Data::U8(vec![1])))]).unwrap();
        // The flags of the local header and of the one in the list.
        let flags = |bytes: Vec<u8>| {
            let list = bytes.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
            [bytes[7], bytes[list + 9]]
        };
        assert_eq!(flags(one("co")), [0, 0]);
        assert_eq!(flags(one("shape_émue_at")), [0x08, 0x08]);
        assert_eq!(read(&one("shape_émue_at")).unwrap()[0].0, "shape_émue_at");
    }

    #[test]
    fn shared_contents_and_names_twice_are_refused() {
        let array = Array::flat(Data::U8(vec![7; 4096]));
        let twice = write(&[("a".into(), array.clone()), ("a".into(), array.clone())]).unwrap();
        assert!(read(&twice).is_err());

        // A second entry in the list that leads to the bytes of the first one.
        let mut bytes = write(&[("a".into(), array)]).unwrap();
        let end = bytes.len() - 22;
        let list = bytes.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
        let mut entry = bytes[list..end].to_vec();
        entry[46] = b'b';
        bytes.splice(end..end, entry.iter().copied());
        let end = bytes.len() - 22;
        bytes[end + 8] = 2;
        bytes[end + 10] = 2;
        assert!(read(&bytes).is_err());
    }

    #[test]
    fn damage_is_noticed() {
        let arrays = vec![(
            "co".to_string(),
            Array::rows(3, Data::F64(vec![1.0, 2.0, 3.0])),
        )];
        let mut bytes = write(&arrays).unwrap();
        for end in 0..bytes.len() {
            assert!(read(&bytes[..end]).is_err());
        }

        let at = bytes
            .windows(8)
            .position(|w| w == 1.0f64.to_le_bytes())
            .unwrap();
        bytes[at + 7] ^= 1;
        assert!(read(&bytes).is_err());
    }
}
