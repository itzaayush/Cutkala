//! Host system memory detection.

/// The computer's total physical memory in bytes, if the system says.
#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn total_physical_memory() -> Option<u64> {
    let content = std::fs::read_to_string("/proc/meminfo").ok()?;
    for line in content.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            let kb: u64 = rest.split_whitespace().next()?.parse().ok()?;
            return Some(kb.saturating_mul(1024));
        }
    }
    None
}

/// The computer's total physical memory in bytes, if the system says.
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
pub fn total_physical_memory() -> Option<u64> {
    let mut bytes = 0u64;
    let mut size = std::mem::size_of::<u64>();
    // SAFETY: `hw.memsize` is a 64-bit value, `size` states the room in `bytes`, and nothing is set.
    let status = unsafe { libc::sysctlbyname(c"hw.memsize".as_ptr(), std::ptr::from_mut(&mut bytes).cast(), &mut size, std::ptr::null_mut(), 0) };
    (status == 0 && bytes > 0).then_some(bytes)
}

/// The computer's total physical memory in bytes, if the system says.
#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
pub fn total_physical_memory() -> Option<u64> {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut status = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    // SAFETY: `status` is a live MEMORYSTATUSEX that states its own size.
    unsafe { GlobalMemoryStatusEx(&mut status) }.ok()?;
    Some(status.ullTotalPhys)
}

#[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos", target_os = "windows")))]
pub fn total_physical_memory() -> Option<u64> {
    None
}

/// Query physical memory available for new work in bytes, when the host can report it.
/// Linux reads `MemAvailable`; other targets avoid adding platform FFI here.
#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn available_physical_memory() -> Option<u64> {
    let content = std::fs::read_to_string("/proc/meminfo").ok()?;
    content
        .lines()
        .find_map(|line| line.strip_prefix("MemAvailable:"))
        .and_then(|rest| rest.split_whitespace().next()?.parse::<u64>().ok())
        .map(|kb| kb.saturating_mul(1024))
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
pub fn available_physical_memory() -> Option<u64> {
    None
}

/// Bytes of decoded frames to keep on a computer with `total_bytes` of memory, so that going back
/// over a clip does not decode it again: 3 GiB with 16 GB (from 14 GiB, as systems reserve some),
/// 1.5 GiB with 8 GB, else 1 GiB. A 4K 10-bit frame takes 25 MB.
pub fn default_frame_budget_for_ram(total_bytes: u64) -> usize {
    if usize::BITS <= 32 {
        return filmcraft_codecs::FRAME_BUDGET;
    }
    if cfg!(target_os = "android") {
        return frame_budget_on_android(total_bytes);
    }
    let budget: u64 = match total_bytes >> 30 {
        14.. => 3 << 30,
        7.. => 3 << 29,
        _ => 1 << 30,
    };
    budget.min(usize::MAX as u64) as usize
}

/// The same on Android, which closes an app that takes too much: 2 GB with 12 GB of memory (from 10
/// GiB, as devices report less than they are sold with), 1 GB with 8 GB, else half of that.
pub fn frame_budget_on_android(total_bytes: u64) -> usize {
    let budget: u64 = match total_bytes >> 30 {
        10.. => 2 << 30,
        6.. => 1 << 30,
        _ => 1 << 29,
    };
    usize::try_from(budget).unwrap_or(filmcraft_codecs::FRAME_BUDGET)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_phone_keeps_fewer_pictures() {
        let mib = |total_mib: u64| super::frame_budget_on_android(total_mib << 20) >> 20;
        // what devices sold with 6, 8, 12 and 16 GB report
        assert_eq!([mib(5_600), mib(7_500), mib(11_300), mib(15_200)], [512, 1024, 2048, 2048]);
    }

    use super::*;

    #[test]
    fn the_frame_budget_follows_the_computers_memory() {
        if usize::BITS <= 32 {
            assert_eq!(default_frame_budget_for_ram(32 << 30), filmcraft_codecs::FRAME_BUDGET);
            return;
        }
        let mib = |total_mib: u64| default_frame_budget_for_ram(total_mib << 20) >> 20;
        assert_eq!([mib(4 << 10), mib((7 << 10) - 1)], [1024, 1024], "below 8 GB");
        assert_eq!([mib(7 << 10), mib(8 << 10), mib((14 << 10) - 1)], [1536, 1536, 1536], "8 GB, and what a system reports of it");
        assert_eq!([mib(14 << 10), mib(16 << 10), mib(64 << 10)], [3072, 3072, 3072], "16 GB and more");
    }

    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    #[test]
    fn the_system_reports_its_memory() {
        let total = total_physical_memory().expect("the total memory");
        assert!((1 << 30..1 << 44).contains(&total), "{total} bytes");
    }
}
