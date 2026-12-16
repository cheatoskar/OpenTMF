//! `pak-tool`: list the TrackMania United Forever packs, extract files, statistics, load bitmaps,
//! dump and probe GBX files with the generic node reader.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use tmf_gbx::archive::{Options, read_archive, read_archive_with, to_json};
use tmf_gbx::feedback::{decode_bitmap, decode_prefix};
use tmf_gbx::gbx::read_header_and_refs;
use tmf_gbx::image::{decode_image, sniff};
use tmf_gbx::{BitmapLoader, PathCatalog};
use tmf_pak::classes::{class_name, ids};
use tmf_pak::{FileRef, Located, PackSet};

/// Game folder of the opened packs; extraction never writes below it.
static GAME_DIR: OnceLock<PathBuf> = OnceLock::new();

#[derive(Parser)]
#[command(about = "Tool for the .pak archives of TrackMania United Forever")]
struct Cli {
    /// Folder with the .pak files and packlist.dat (default: tmf-paths discovery, TMF_PACKS)
    #[arg(long, global = true)]
    packs: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// List files
    List {
        /// Only paths containing this text (also the plain path, case-insensitive)
        #[arg(long)]
        filter: Option<String>,
        /// Only this class (hex, e.g. 09011000)
        #[arg(long)]
        class: Option<String>,
        /// Resolve and print plain paths of hashed files (slower)
        #[arg(long)]
        plain: bool,
    },
    /// Write one file, decrypted and unpacked, below the extract folder (TMF_EXTRACT_DIR).
    /// With `--class`: every file of that class into the folder `<path>` (then without `out`).
    Extract {
        path: String,
        out: Option<PathBuf>,
        /// Write every file of this class (hex) into the target folder `path`
        #[arg(long)]
        class: Option<String>,
    },
    /// Statistics over all packs
    Stats,
    /// Load a CPlugBitmap and show format and size
    Bitmap { source_path: String },
    /// Read any GBX file with the generic node reader and print class, chunks and fields as JSON
    Dump {
        path: String,
        /// Also write the decoded file below the extract folder (if incomplete: the rest decoded
        /// without further feedback, for diagnosis)
        #[arg(long)]
        out: Option<PathBuf>,
        /// Override feedback values, `class=value` in hex, comma separated (for probing)
        #[arg(long)]
        feedback: Option<String>,
    },
    /// Find the feedback value of a class: read the file once per candidate value
    Probe {
        path: String,
        /// Class whose feedback is probed (hex, default: root class)
        #[arg(long)]
        class: Option<String>,
        /// Candidate values (hex, comma separated; default: all known class ids and 0)
        #[arg(long)]
        candidates: Option<String>,
        /// Number of ranked candidates to print
        #[arg(long, default_value_t = 12)]
        top: usize,
        /// Fixed feedback values of other classes, `class=value` in hex, comma separated
        #[arg(long)]
        feedback: Option<String>,
    },
    /// Share of files per class that the generic node reader reads completely
    ParseStats {
        /// Only these classes (hex, comma separated)
        #[arg(long)]
        class: Option<String>,
        /// Only paths containing this text
        #[arg(long)]
        filter: Option<String>,
        /// Print up to N failures per class
        #[arg(long, default_value_t = 3)]
        failures: usize,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let t = Instant::now();
    let packs = tmf_paths::find_packs(cli.packs.as_deref()).with_context(|| {
        let tried: Vec<String> = tmf_paths::packs_candidates().iter().map(|p| p.display().to_string()).collect();
        format!("Packs folder not found (set --packs or TMF_PACKS; checked: {})", tried.join(", "))
    })?;
    let _ = GAME_DIR.set(tmf_paths::game_dir_of(&packs));
    let set = PackSet::open(&packs).with_context(|| format!("open paks in {}", packs.display()))?;
    eprintln!(
        "{} paks opened in {:.2} s",
        set.packs().len(),
        t.elapsed().as_secs_f32()
    );
    match cli.cmd {
        Cmd::List {
            filter,
            class,
            plain,
        } => list(&set, filter, class, plain),
        Cmd::Extract { path, out, class } => match (out, class) {
            (Some(out), None) => extract(&set, &path, &out),
            (None, Some(class)) => extract_class(&set, &class, Path::new(&path)),
            _ => {
                bail!("either `extract <path> <target>` or `extract --class <hex> <target folder>`")
            }
        },
        Cmd::Stats => stats(&set),
        Cmd::Bitmap { source_path } => bitmap(&set, &source_path),
        Cmd::Dump {
            path,
            out,
            feedback,
        } => dump(&set, &path, out.as_deref(), feedback.as_deref()),
        Cmd::Probe {
            path,
            class,
            candidates,
            top,
            feedback,
        } => probe(&set, &path, class.as_deref(), candidates.as_deref(), top, feedback.as_deref()),
        Cmd::ParseStats {
            class,
            filter,
            failures,
        } => parse_stats(&set, class.as_deref(), filter.as_deref(), failures),
    }
}

fn cls(id: u32) -> String {
    match class_name(id) {
        Some(n) => n.to_string(),
        None => format!("{id:08x}"),
    }
}

fn list(set: &PackSet, filter: Option<String>, class: Option<String>, plain: bool) -> Result<()> {
    let class = class
        .map(|c| u32::from_str_radix(c.trim_start_matches("0x"), 16))
        .transpose()
        .context("--class expects a hex number")?;
    let catalog = plain.then(|| PathCatalog::build(set));
    let filter = filter.map(|f| f.to_ascii_lowercase());
    let mut n = 0;
    for e in set.list() {
        if class.is_some_and(|c| c != e.class_id) {
            continue;
        }
        let plain_path = catalog
            .as_ref()
            .and_then(|c| c.plain_path(e.file_ref))
            .filter(|p| *p != e.path);
        if let Some(f) = &filter {
            let hit = e.path.to_ascii_lowercase().contains(f)
                || plain_path.is_some_and(|p| p.to_ascii_lowercase().contains(f));
            if !hit {
                continue;
            }
        }
        n += 1;
        println!(
            "{}:{}\t{}\t{}\t{}{}{}",
            e.pack,
            e.path,
            cls(e.class_id),
            e.size,
            if e.desc.is_encrypted() { "E" } else { "-" },
            if e.desc.is_compressed() { "Z" } else { "-" },
            plain_path.map(|p| format!("\t{p}")).unwrap_or_default()
        );
    }
    eprintln!("{n} files");
    Ok(())
}

/// Absolute path without `..`; the deepest existing ancestor is canonicalized so symlinks cannot
/// lead out of the extract folder.
fn resolve(p: &Path) -> Result<PathBuf> {
    if p.components().any(|c| c == Component::ParentDir) {
        bail!("`..` not allowed in path: {}", p.display());
    }
    let abs = std::path::absolute(p)?;
    let mut rest = Vec::new();
    let mut base = abs.as_path();
    loop {
        if let Ok(c) = base.canonicalize() {
            return Ok(rest.iter().rev().fold(c, |acc, name| acc.join(name)));
        }
        match (base.file_name(), base.parent()) {
            (Some(name), Some(parent)) => {
                rest.push(name.to_owned());
                base = parent;
            }
            _ => return Ok(abs),
        }
    }
}

fn is_inside(path: &Path, base: &Path) -> bool {
    let norm = |p: &Path| -> Vec<String> {
        p.components()
            .map(|c| {
                let s = c.as_os_str().to_string_lossy();
                if cfg!(windows) { s.to_lowercase() } else { s.into_owned() }
            })
            .collect()
    };
    norm(path).starts_with(&norm(base))
}

/// Root of the working copy that contains `start` (nearest ancestor with `.git`).
fn repo_root(start: &Path) -> Option<PathBuf> {
    start.ancestors().find(|a| a.join(".git").exists()).map(Path::to_path_buf)
}

/// Folders game data must never be written into: the game folder, the repos and the game's user
/// folders (`Documents\TrackMania`).
fn forbidden_dirs() -> Result<Vec<PathBuf>> {
    let mut forbidden: Vec<PathBuf> = Vec::new();
    forbidden.extend(GAME_DIR.get().map(|g| resolve(g)).transpose()?);
    forbidden.extend(repo_root(Path::new(env!("CARGO_MANIFEST_DIR"))).map(|r| resolve(&r)).transpose()?);
    forbidden.extend(std::env::current_dir().ok().and_then(|d| repo_root(&d)).map(|r| resolve(&r)).transpose()?);
    for d in tmf_paths::user_dirs_for(GAME_DIR.get().map(|g| g.join("Packs")).as_deref()) {
        forbidden.push(resolve(&d)?);
    }
    Ok(forbidden)
}

/// The extract folder (`tmf_paths::extract_dir`); never inside a forbidden folder.
fn extract_root() -> Result<PathBuf> {
    let root = tmf_paths::extract_dir().context("Cannot determine extraction folder (set TMF_EXTRACT_DIR)")?;
    let root = resolve(&root)?;
    if let Some(bad) = forbidden_dirs()?.iter().find(|f| is_inside(&root, f)) {
        bail!("Extraction folder {} is inside {} (game data never goes into the repo or the game folder)", root.display(), bad.display());
    }
    Ok(root)
}

/// Checks that `out` lies below the extract folder (without `..`) and, since the extract folder may
/// itself contain a forbidden folder, that `out` is not inside one either.
fn checked_extract_target(out: &Path) -> Result<PathBuf> {
    let root = extract_root()?;
    let target = resolve(out)?;
    if !is_inside(&target, &root) {
        bail!("Target must be under {} (TMF_EXTRACT_DIR changes the folder)", root.display());
    }
    if let Some(bad) = forbidden_dirs()?.iter().find(|f| is_inside(&target, f)) {
        bail!("Target {} is inside {} (game data never goes into the repo, the game folder or Documents\\TrackMania)", target.display(), bad.display());
    }
    Ok(std::path::absolute(out)?)
}

fn extract_class(set: &PackSet, class: &str, dir: &Path) -> Result<()> {
    let class = u32::from_str_radix(class.trim_start_matches("0x"), 16)?;
    checked_extract_target(dir)?;
    let (mut ok, mut failed) = (0, 0);
    for e in set.find_by_class(class) {
        let name = format!("{}_{}", e.pack, e.path.replace('\\', "_"));
        match extract(set, &format!("{}:{}", e.pack, e.path), &dir.join(name)) {
            Ok(()) => ok += 1,
            Err(err) => {
                failed += 1;
                eprintln!("{}:{}: {err:#}", e.pack, e.path);
            }
        }
    }
    println!("{ok} extracted, {failed} failed");
    Ok(())
}

fn extract(set: &PackSet, path: &str, out: &Path) -> Result<()> {
    let out = checked_extract_target(out)?;
    let r = set
        .resolve(path)
        .with_context(|| format!("{path} not found"))?;
    let desc = set.desc(r);
    let bitmap = (desc.class_id == ids::CPLUG_BITMAP)
        .then(|| decode_bitmap(set.open_stream_ref(r)?).map_err(anyhow::Error::from))
        .transpose();
    let bytes = if let Ok(Some(info)) = bitmap {
        info.bytes
    } else {
        if let Err(e) = bitmap {
            eprintln!("Warning: bitmap parser with feedback fails ({e}), reading without feedback");
        }
        set.read_ref(r).context(
            "Reading without feedback failed (encrypted GBX may need parser feedback)",
        )?
    };
    if let Some(parent) = out.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&out, &bytes)?;
    println!(
        "{}:{} ({}, {} Bytes) -> {}",
        set.pack_of(r).name(),
        desc.path,
        cls(desc.class_id),
        bytes.len(),
        out.display()
    );
    Ok(())
}

fn bitmap(set: &PackSet, source: &str) -> Result<()> {
    let loader = BitmapLoader::new(set);
    let t = Instant::now();
    let r = loader.resolve(source)?;
    let bytes = set.read_located(&r.image)?;
    let img = decode_image(&bytes)?;
    println!(
        "Bitmap:      {}:{}",
        set.pack_of(r.bitmap).name(),
        set.desc(r.bitmap).path
    );
    if let Some(p) = &r.bitmap_plain_path {
        println!("  Plaintext: {p}");
    }
    match &r.image {
        Located::Pak(i) => println!(
            "Image file:  {}:{} ({})",
            set.pack_of(*i).name(),
            set.desc(*i).path,
            cls(set.desc(*i).class_id)
        ),
        Located::Loose(p) => println!("Image file:  loose: {}", p.display()),
    }
    println!("  Plaintext: {}", r.image_plain_path);
    println!("Source:      {}", img.source);
    println!("Format:      {:?}", img.format);
    println!("Size:        {} x {}", img.width, img.height);
    println!("Mip levels:  {}", img.mip_levels());
    println!("Cube-Map:    {}", img.cube);
    if let Some(c) = r.render_class {
        println!("Render:      {}", cls(c));
    }
    println!(
        "Bytes:       {} (level 0: {})",
        img.mips.iter().map(Vec::len).sum::<usize>(),
        img.mips[0].len()
    );
    println!(
        "Feedback:    {} values, encrypted: {}",
        r.info.feedback_count,
        set.desc(r.bitmap).is_encrypted()
    );
    eprintln!("loaded in {:.2} s", t.elapsed().as_secs_f32());
    Ok(())
}

fn stats(set: &PackSet) -> Result<()> {
    // 1. Files per pack
    println!("== Files per pak ==");
    println!(
        "{:<10} {:>7} {:>12} {:>12} {:>8} {:>8}",
        "Pak", "Files", "Bytes", "packed", "encr.", "zlib"
    );
    for p in set.packs() {
        let total: u64 = p.files.iter().map(|f| u64::from(f.uncompressed_size)).sum();
        let packed: u64 = p.files.iter().map(|f| u64::from(f.packed_size())).sum();
        println!(
            "{:<10} {:>7} {:>12} {:>12} {:>8} {:>8}",
            p.name(),
            p.files.len(),
            total,
            packed,
            p.files.iter().filter(|f| f.is_encrypted()).count(),
            p.files.iter().filter(|f| f.is_compressed()).count()
        );
    }

    // 2. Files per class
    println!("\n== Files per class (all paks) ==");
    let mut per_class: BTreeMap<u32, (usize, BTreeMap<String, usize>)> = BTreeMap::new();
    for e in set.list() {
        let c = per_class.entry(e.class_id).or_default();
        c.0 += 1;
        *c.1.entry(e.pack.to_string()).or_default() += 1;
    }
    let mut rows: Vec<_> = per_class.into_iter().collect();
    rows.sort_by(|a, b| b.1.0.cmp(&a.1.0).then(a.0.cmp(&b.0)));
    for (id, (n, packs)) in rows {
        let detail: Vec<String> = packs.iter().map(|(p, k)| format!("{p} {k}")).collect();
        println!(
            "{:08x} {:<36} {:>6}   {}",
            id,
            cls(id),
            n,
            detail.join(", ")
        );
    }

    // 3. Bitmaps from Stadium and Speed
    let t = Instant::now();
    let catalog = PathCatalog::build(set);
    eprintln!(
        "Pfadkatalog: {} Klartextpfade in {:.2} s",
        catalog.len(),
        t.elapsed().as_secs_f32()
    );
    let loader = BitmapLoader::with_catalog(set, catalog.clone());
    for pack_name in ["Stadium", "Speed"] {
        let Some(pi) = set.packs().iter().position(|p| p.name() == pack_name) else {
            println!("\n(pak {pack_name} missing)");
            continue;
        };
        let pack = &set.packs()[pi];
        let t = Instant::now();
        let mut formats: BTreeMap<String, usize> = BTreeMap::new();
        let mut sizes: BTreeMap<String, usize> = BTreeMap::new();
        let mut failures: BTreeMap<&'static str, Vec<String>> = BTreeMap::new();
        let mut cube = 0;
        let mut render: BTreeMap<String, usize> = BTreeMap::new();
        let mut encrypted_over_page = 0;
        let mut ok = 0;
        let mut total = 0;
        for (fi, f) in pack.files.iter().enumerate() {
            if f.class_id != ids::CPLUG_BITMAP {
                continue;
            }
            total += 1;
            if f.is_encrypted() && f.uncompressed_size > 256 {
                encrypted_over_page += 1;
            }
            let r = FileRef {
                pack: pi,
                index: fi,
            };
            let res = loader.resolve_ref(r, None).and_then(|rb| {
                let bytes = set.read_located(&rb.image)?;
                let img = decode_image(&bytes)?;
                Ok((rb, img, sniff(&bytes)))
            });
            match res {
                Ok((rb, img, _)) => {
                    ok += 1;
                    *formats
                        .entry(format!("{:<14} -> {:?}", img.source, img.format))
                        .or_default() += 1;
                    *sizes
                        .entry(format!("{}x{}", img.width, img.height))
                        .or_default() += 1;
                    if img.cube {
                        cube += 1;
                    }
                    if let Some(c) = rb.render_class {
                        *render.entry(cls(c)).or_default() += 1;
                    }
                }
                Err(e) => {
                    let name = catalog.plain_path(r).unwrap_or(&f.path).to_string();
                    failures
                        .entry(e.kind())
                        .or_default()
                        .push(format!("{name}: {e}"));
                }
            }
        }
        println!("\n== CPlugBitmaps in {pack_name}.pak ==");
        println!(
            "loaded: {ok} of {total} ({:.1} %), {:.2} s; encrypted and > 256 bytes (feedback needed): {encrypted_over_page}",
            100.0 * ok as f64 / total.max(1) as f64,
            t.elapsed().as_secs_f32()
        );
        println!("-- Bildformate --");
        for (f, n) in &formats {
            println!("  {n:>5}  {f}");
        }
        println!("  Cube-Maps: {cube}");
        if !render.is_empty() {
            println!("  Render node: {render:?}");
        }
        let mut sizes: Vec<_> = sizes.into_iter().collect();
        sizes.sort_by_key(|s| std::cmp::Reverse(s.1));
        println!(
            "-- most frequent sizes -- {}",
            sizes
                .iter()
                .take(10)
                .map(|(s, n)| format!("{s}: {n}"))
                .collect::<Vec<_>>()
                .join(", ")
        );
        if !failures.is_empty() {
            println!("-- failures by cause --");
            for (kind, list) in &failures {
                println!("  {kind}: {}", list.len());
                for l in list.iter().take(8) {
                    println!("    {l}");
                }
            }
        }
    }

    // 4. Vehicles
    println!("\n== Vehicles (CGameCtnCollectorVehicle -> CSceneVehicleCar -> CPlugSolid) ==");
    for (pi, pack) in set.packs().iter().enumerate() {
        for (fi, f) in pack.files.iter().enumerate() {
            if f.class_id != ids::CGAME_CTN_COLLECTOR_VEHICLE {
                continue;
            }
            let r = FileRef {
                pack: pi,
                index: fi,
            };
            let plain = catalog.plain_path(r).unwrap_or(&f.path).to_string();
            println!("{}: {}", pack.name(), plain);
            let cars = refs_of_class(set, &catalog, r, &plain, ids::CSCENE_VEHICLE_CAR);
            if cars.is_empty() {
                println!("    (no CSceneVehicleCar found)");
            }
            for (car, car_plain) in cars {
                println!(
                    "    CSceneVehicleCar  {car_plain}  [{}:{}]",
                    set.pack_of(car).name(),
                    set.desc(car).path
                );
                for (solid, solid_plain) in
                    refs_of_class(set, &catalog, car, &car_plain, ids::CPLUG_SOLID)
                {
                    let d = set.desc(solid);
                    println!(
                        "    CPlugSolid        {solid_plain}  [{}:{}, {} Bytes{}]",
                        set.pack_of(solid).name(),
                        d.path,
                        d.uncompressed_size,
                        if d.is_compressed() && d.is_encrypted() {
                            ", zlib+encrypted: needs solid feedback parser"
                        } else {
                            ""
                        }
                    );
                }
            }
        }
    }
    Ok(())
}

/// External references of a file to a class (via the reference table).
fn refs_of_class(
    set: &PackSet,
    catalog: &PathCatalog,
    r: FileRef,
    plain: &str,
    class_id: u32,
) -> Vec<(FileRef, String)> {
    let Ok(stream) = set.open_stream_ref(r) else {
        return Vec::new();
    };
    let Ok(prefix) = decode_prefix(stream) else {
        return Vec::new();
    };
    let Ok((_, refs, _)) = read_header_and_refs(&prefix) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for ext in &refs.refs {
        let Some(target) = refs.resolve(plain, ext) else {
            continue;
        };
        let found = set.packs()[r.pack]
            .find(&target)
            .map(|index| FileRef {
                pack: r.pack,
                index,
            })
            .or_else(|| set.resolve(&target));
        if let Some(t) = found
            && set.desc(t).class_id == class_id
        {
            let p = catalog.plain_path(t).map(str::to_string).unwrap_or(target);
            out.push((t, p));
        }
    }
    out
}

fn parse_class_list(list: &str) -> Result<Vec<u32>> {
    list.split(',')
        .map(|c| {
            u32::from_str_radix(c.trim().trim_start_matches("0x"), 16)
                .with_context(|| format!("class {c:?} is not hex"))
        })
        .collect()
}

fn parse_overrides(feedback: Option<&str>) -> Result<std::collections::HashMap<u32, u32>> {
    let mut overrides = std::collections::HashMap::new();
    for kv in feedback.unwrap_or("").split(',').filter(|s| !s.is_empty()) {
        let (k, v) = kv.split_once('=').context("--feedback expects class=value")?;
        overrides.insert(parse_class_list(k)?[0], parse_class_list(v)?[0]);
    }
    Ok(overrides)
}

fn dump(set: &PackSet, path: &str, out: Option<&Path>, feedback: Option<&str>) -> Result<()> {
    let overrides = parse_overrides(feedback)?;
    if Path::new(path).is_file() {
        let a = tmf_gbx::archive::read_loose(&std::fs::read(path)?)?;
        eprintln!("{path} (loose, {} bytes), complete: {}", a.size, a.complete);
        print!("{}", to_json(&a));
        return Ok(());
    }
    let r = set
        .resolve(path)
        .with_context(|| format!("{path} not found"))?;
    let t = Instant::now();
    let opts = Options {
        feedback_overrides: overrides,
        ..Options::default()
    };
    let a = read_archive_with(set.open_stream_ref(r)?, &opts);
    eprintln!(
        "{}:{} ({} bytes) read in {:.1} ms, complete: {}",
        set.pack_of(r).name(),
        set.desc(r).path,
        a.size,
        t.elapsed().as_secs_f64() * 1e3,
        a.complete
    );
    print!("{}", to_json(&a));
    if let Some(out) = out {
        let out = checked_extract_target(out)?;
        // Incomplete: decode the rest without further feedback (for diagnosis; wrong after the
        // stop at every page start).
        let bytes = match a.bytes {
            Some(b) => b,
            None => {
                let opts = Options {
                    decode_tail: true,
                    ..opts
                };
                let t = read_archive_with(set.open_stream_ref(r)?, &opts);
                eprintln!("incomplete: rest decoded without feedback (unverified)");
                t.unverified_bytes.context("stream could not be decoded to the end")?
            }
        };
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&out, bytes)?;
        eprintln!("-> {}", out.display());
    }
    Ok(())
}

fn parse_stats(
    set: &PackSet,
    class: Option<&str>,
    filter: Option<&str>,
    max_failures: usize,
) -> Result<()> {
    let classes = class.map(parse_class_list).transpose()?;
    let filter = filter.map(str::to_ascii_lowercase);
    let catalog = PathCatalog::build(set);
    #[derive(Default)]
    struct Row {
        total: usize,
        complete: usize,
        verified: usize,
        plain: usize,
        failures: BTreeMap<String, Vec<String>>,
    }
    let mut rows: BTreeMap<u32, Row> = BTreeMap::new();
    let mut raw: BTreeMap<u32, usize> = BTreeMap::new();
    let t = Instant::now();
    for e in set.list() {
        if classes.as_ref().is_some_and(|c| !c.contains(&e.class_id)) {
            continue;
        }
        let plain_path = catalog.plain_path(e.file_ref).unwrap_or(e.path);
        if let Some(f) = &filter
            && !plain_path.to_ascii_lowercase().contains(f)
            && !e.path.to_ascii_lowercase().contains(f)
        {
            continue;
        }
        let a = match set.open_stream_ref(e.file_ref) {
            Ok(s) => read_archive(s),
            Err(err) => {
                let row = rows.entry(e.class_id).or_default();
                row.total += 1;
                row.failures
                    .entry("open".into())
                    .or_default()
                    .push(format!("{}:{plain_path}: {err}", e.pack));
                continue;
            }
        };
        // Raw files (DDS, TGA, shader text, ...) carry a class id but are not GBX.
        if a.parsed < 4 && a.stop.as_ref().is_some_and(|s| s.message.contains("not a GBX")) {
            *raw.entry(e.class_id).or_default() += 1;
            continue;
        }
        let row = rows.entry(e.class_id).or_default();
        row.total += 1;
        if !e.desc.is_encrypted() || e.desc.uncompressed_size <= 256 {
            row.plain += 1;
        }
        if a.complete {
            row.complete += 1;
            if a.verified() {
                row.verified += 1;
            } else {
                let v: Vec<String> = a.unknown_feedback.iter().map(|c| cls(*c)).collect();
                row.failures
                    .entry(format!("complete, feedback unknown: {}", v.join(", ")))
                    .or_default()
                    .push(format!("{}:{plain_path}", e.pack));
            }
            continue;
        }
        let stop = a.stop.as_ref();
        let key = match stop {
            Some(s) => match (s.class_id(), s.chunk_id()) {
                (Some(c), Some(k)) => format!("{} chunk {k:08x}", cls(c)),
                (Some(c), None) => format!("{} (node start)", cls(c)),
                _ => short_message(&s.message),
            },
            None => "?".into(),
        };
        row.failures.entry(key).or_default().push(format!(
            "{}:{plain_path}: {}",
            e.pack,
            stop.map(|s| s.message.as_str()).unwrap_or("")
        ));
    }
    let mut list: Vec<_> = rows.into_iter().collect();
    list.sort_by_key(|r| std::cmp::Reverse(r.1.total));
    println!(
        "{:<36} {:>6} {:>9} {:>9} {:>7}  {:>8}",
        "class", "files", "complete", "verified", "%", "trivial"
    );
    let (mut all, mut ok, mut ver) = (0, 0, 0);
    for (id, row) in &list {
        all += row.total;
        ok += row.complete;
        ver += row.verified;
        println!(
            "{:<36} {:>6} {:>9} {:>9} {:>6.1}%  {:>8}",
            cls(*id),
            row.total,
            row.complete,
            row.verified,
            100.0 * row.verified as f64 / row.total.max(1) as f64,
            row.plain
        );
        let mut causes: Vec<_> = row.failures.iter().collect();
        causes.sort_by_key(|c| std::cmp::Reverse(c.1.len()));
        for (cause, l) in causes.iter().take(6) {
            println!("    {:>5}  {cause}", l.len());
            for x in l.iter().take(max_failures) {
                println!("           {x}");
            }
        }
    }
    println!(
        "total: {ok} of {all} complete, {ver} verified ({:.1} %), {:.1} s",
        100.0 * ver as f64 / all.max(1) as f64,
        t.elapsed().as_secs_f32()
    );
    let raw_list: Vec<String> = raw.iter().map(|(c, n)| format!("{} {n}", cls(*c))).collect();
    println!(
        "not GBX (raw files, not counted): {} ({})",
        raw.values().sum::<usize>(),
        raw_list.join(", ")
    );
    println!(
        "complete = parsed to the end; verified = complete and every needed feedback value known"
    );
    println!("% = verified; trivial = not encrypted or <= 256 bytes (decodes without feedback)");
    Ok(())
}

fn short_message(m: &str) -> String {
    m.split(" (offset").next().unwrap_or(m).chars().take(60).collect()
}

fn probe(
    set: &PackSet,
    path: &str,
    class: Option<&str>,
    candidates: Option<&str>,
    top: usize,
    feedback: Option<&str>,
) -> Result<()> {
    let fixed = parse_overrides(feedback)?;
    // `path` is a file, or `all:<class hex>` for every encrypted file of that root class.
    let files: Vec<FileRef> = match path.strip_prefix("all:") {
        Some(c) => {
            let c = parse_class_list(c)?[0];
            set.list()
                .into_iter()
                .filter(|e| e.class_id == c && e.desc.is_encrypted() && e.desc.uncompressed_size > 256)
                .map(|e| e.file_ref)
                .collect()
        }
        None => vec![set.resolve(path).with_context(|| format!("{path} not found"))?],
    };
    let first = files.first().context("no files")?;
    let class = match class {
        Some(c) => parse_class_list(c)?[0],
        None => read_archive(set.open_stream_ref(*first)?).class_id(),
    };
    let mut cands: Vec<u32> = match candidates {
        Some(c) => parse_class_list(c)?,
        None => {
            let mut v: Vec<u32> = tmf_pak::classes::CLASS_NAMES.iter().map(|(id, _)| *id).collect();
            v.extend([0, 0x2400_5000, 0x2401_c000]);
            v
        }
    };
    cands.sort_unstable();
    cands.dedup();
    let mut results = Vec::new();
    for c in cands {
        let mut overrides = fixed.clone();
        overrides.insert(class, c);
        let opts = Options {
            feedback_overrides: overrides,
            decode_tail: true,
            ..Options::default()
        };
        let (mut complete, mut stream_ok, mut parsed, mut noise) = (0, 0, 0, 0);
        let mut msg = None;
        for f in &files {
            let a = read_archive_with(set.open_stream_ref(*f)?, &opts);
            complete += a.complete as usize;
            stream_ok += (a.complete || a.unverified_bytes.is_some()) as usize;
            parsed += a.parsed;
            noise += a.float_noise();
            if msg.is_none() {
                msg = a.stop.map(|s| s.message);
            }
        }
        results.push((complete, stream_ok, parsed, std::cmp::Reverse(noise), c, msg));
    }
    results.sort_by_key(|r| std::cmp::Reverse((r.0, r.1, r.2, r.3)));
    println!(
        "probing feedback of {} over {} file(s), {} candidates",
        cls(class),
        files.len(),
        results.len()
    );
    for (complete, ok, parsed, noise, c, msg) in results.iter().take(top) {
        println!(
            "  {c:08x} {:<34} complete={complete} stream_ok={ok} parsed={parsed} float_noise={} {}",
            cls(*c),
            noise.0,
            msg.as_deref().unwrap_or("")
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inside_compares_whole_components() {
        assert!(is_inside(Path::new("/a/b/c"), Path::new("/a/b")));
        assert!(is_inside(Path::new("/a/b"), Path::new("/a/b")));
        assert!(!is_inside(Path::new("/a/bc"), Path::new("/a/b")));
    }

    #[test]
    fn parent_dir_is_rejected() {
        assert!(resolve(Path::new("a/../b")).is_err());
        assert!(resolve(Path::new("a/b")).is_ok());
    }

    #[test]
    fn repo_root_finds_this_checkout() {
        let root = repo_root(Path::new(env!("CARGO_MANIFEST_DIR"))).expect("repo");
        assert!(is_inside(Path::new(env!("CARGO_MANIFEST_DIR")), &root));
    }
}
