//! Asks every Intel encoder probe at the same time, as start-up and the export panel can.
//! A driver that cannot take that crashes this process (Windows, Intel graphics).
fn main() {
    #[cfg(target_os = "windows")]
    {
        use filmcraft_platform::qsv::{av1_available, av1_hdr_available, hevc_available, hevc_hdr_available};
        let probes: [fn() -> bool; 4] = [hevc_available, av1_available, hevc_hdr_available, av1_hdr_available];
        let answers = probes.map(|probe| std::thread::spawn(probe)).map(|thread| thread.join().ok());
        println!("{answers:?}");
    }
}
