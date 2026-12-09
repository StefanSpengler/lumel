//! (ignored) Where decoding the showcase's PNGs spends its time, step by
//! step, the fast reader beside the old one. Median of 7.
//! `cargo test --release --lib png_steps -- --ignored --nocapture`

use super::same::stream;
use super::*;

#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentThread() -> isize;
    fn QueryThreadCycleTime(thread: isize, cycles: *mut u64) -> i32;
}

/// This thread's processor cycles so far: steadier than the clock on a busy machine.
fn cycles() -> u64 {
    let mut n = 0;
    unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut n) };
    n
}

/// The median of 7 runs, in millions of this thread's cycles.
fn median_ms(mut run: impl FnMut()) -> f64 {
    let mut times: Vec<f64> = (0..7)
        .map(|_| {
            let start = cycles();
            run();
            (cycles() - start) as f64 / 1e6
        })
        .collect();
    times.sort_by(f64::total_cmp);
    times[3]
}

#[test]
#[ignore]
fn png_steps() {
    let names = ["granite", "limestone", "sandstone"];
    let files: Vec<Vec<u8>> = names
        .iter()
        .flat_map(|n| ["color", "arm", "normal"].map(move |p| format!("scenes/showcase/{n}-{p}.png")))
        .map(|path| std::fs::read(path).unwrap())
        .collect();
    let streams: Vec<Vec<u8>> = files.iter().map(|f| stream(f)).collect();
    let raws: Vec<Vec<u8>> = streams.iter().map(|s| inflate::inflate(s, usize::MAX).unwrap()).collect();
    let mb = raws.iter().map(Vec::len).sum::<usize>() as f64 / 1e6;
    println!("{} files, {mb:.1} MB unpacked", files.len());
    let crc = median_ms(|| files.iter().for_each(|f| _ = std::hint::black_box(crc32(f))));
    let adler = median_ms(|| raws.iter().for_each(|r| _ = std::hint::black_box(adler32(r))));
    let mut kinds = [0usize; 5];
    for r in &raws {
        let stride = if r.len() > 2_000_000 { 1024 * 3 } else { 512 * 3 };
        r.chunks(stride + 1).for_each(|row| kinds[row[0] as usize] += 1);
    }
    println!("rows by filter: {kinds:?}");
    let unfilter = median_ms(|| {
        for r in &raws {
            let stride = if r.len() > 2_000_000 { 1024 * 3 } else { 512 * 3 };
            let mut r = r.clone();
            let zeros = vec![0u8; stride];
            for y in 0..r.len() / (stride + 1) {
                let (done, rest) = r.split_at_mut(y * (stride + 1));
                let above = if y == 0 { &zeros[..] } else { &done[done.len() - stride..] };
                let (kind, row) = rest[..stride + 1].split_first_mut().unwrap();
                filter::unfilter_row(*kind, row, above, 3);
            }
            std::hint::black_box(r);
        }
    });
    let copy = median_ms(|| raws.iter().for_each(|r| drop(std::hint::black_box(r.clone()))));
    println!("unfilter {unfilter:.1} M cycles (with a copy of {copy:.1})");
    let touch = median_ms(|| {
        for r in &raws {
            let mut v = vec![0u8; r.len()];
            v.iter_mut().step_by(4096).for_each(|b| *b = 1);
            std::hint::black_box(v);
        }
    });
    println!("fresh output buffers, each page touched once: {touch:.1} M cycles");
    let new = median_ms(|| streams.iter().for_each(|s| drop(inflate::inflate(s, usize::MAX).unwrap())));
    let old = median_ms(|| streams.iter().for_each(|s| drop(old_inflate::inflate(s, usize::MAX).unwrap())));
    let whole = median_ms(|| files.iter().for_each(|f| drop(decode_rgba(f).unwrap())));
    let old_whole = median_ms(|| files.iter().for_each(|f| drop(old_decode::decode_rgba(f).unwrap())));
    println!("crc32 {crc:.1} M cycles, adler32 {adler:.1} M cycles");
    println!("inflate {new:.1} M cycles ({:.2} cycles a byte), old {old:.1} M cycles", new / mb);
    println!("whole decode {whole:.1} M cycles, old {old_whole:.1} M cycles");
}
