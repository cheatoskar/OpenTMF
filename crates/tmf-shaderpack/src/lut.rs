//! Adobe/Resolve `.cube` 3D LUTs: `LUT_3D_SIZE` 2..64, domain 0..1 (the rule of TMVS `lut.h`).

#[derive(Clone, Debug, PartialEq)]
pub struct Lut {
    pub name: String,
    pub size: u32,
    /// RGBA, red fastest, then green, then blue (`size³ × 4`).
    pub rgba: Vec<f32>,
}

pub fn parse_cube(text: &str) -> Result<Lut, String> {
    let mut size = 0u32;
    let mut rgba = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut it = line.split_whitespace();
        let first = it.next().unwrap_or("");
        match first {
            "TITLE" => continue,
            "LUT_1D_SIZE" => return Err("1D LUTs are not supported".into()),
            "LUT_3D_SIZE" => {
                size = it.next().and_then(|s| s.parse().ok()).ok_or("LUT_3D_SIZE without a number")?;
                if !(2..=64).contains(&size) {
                    return Err(format!("LUT_3D_SIZE {size} outside 2..64"));
                }
                rgba.reserve((size * size * size * 4) as usize);
                continue;
            }
            "DOMAIN_MIN" | "DOMAIN_MAX" => {
                let want = if first == "DOMAIN_MIN" { 0.0 } else { 1.0 };
                let v: Vec<f32> = it.filter_map(|s| s.parse().ok()).collect();
                if v.len() != 3 || v.iter().any(|x| (x - want).abs() > 1e-6) {
                    return Err(format!("{first} must be {want} {want} {want}"));
                }
                continue;
            }
            _ if first.starts_with(|c: char| c.is_ascii_alphabetic()) => continue,
            _ => {}
        }
        let v: Vec<f32> = line.split_whitespace().filter_map(|s| s.parse().ok()).collect();
        if v.len() != 3 {
            return Err(format!("bad data line \"{line}\""));
        }
        rgba.extend_from_slice(&[v[0], v[1], v[2], 1.0]);
    }
    if size == 0 {
        return Err("no LUT_3D_SIZE".into());
    }
    let n = (size * size * size) as usize;
    if rgba.len() != n * 4 {
        return Err(format!("{} entries, LUT_3D_SIZE {size} needs {n}", rgba.len() / 4));
    }
    Ok(Lut { name: String::new(), size, rgba })
}
