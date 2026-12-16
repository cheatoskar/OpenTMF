//! `dumpbody <gbx> <out>`: write the (LZO-decompressed) body of a GBX file.

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [input, out] = args.as_slice() else {
        eprintln!("usage: dumpbody <gbx> <out>");
        std::process::exit(2);
    };
    let gbx = tmf_gbx::Gbx::parse(&std::fs::read(input).expect("read")).expect("gbx");
    std::fs::write(out, &gbx.body).expect("write");
    println!("class {:#010x}, body {} bytes", gbx.header.class_id, gbx.body.len());
}
