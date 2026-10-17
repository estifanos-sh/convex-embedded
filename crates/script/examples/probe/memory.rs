//! The process's memory as the OS judges it: `phys_footprint` and its lifetime peak on Apple
//! (`TASK_VM_INFO`), `VmRSS` and `VmHWM` on Linux and Android.

#[derive(Clone, Copy, Default)]
pub(crate) struct Memory {
    pub(crate) resident: f64,
    pub(crate) peak: f64,
}

#[cfg(target_vendor = "apple")]
pub(crate) fn now() -> Memory {
    // `task_vm_info` up to `ledger_phys_footprint_peak`: the kernel fills as much as `count` asks.
    #[repr(C)]
    #[derive(Default)]
    struct VmInfo {
        virtual_size: u64,
        region_count: i32,
        page_size: i32,
        resident_size: u64,
        resident_size_peak: u64,
        device: u64,
        device_peak: u64,
        internal: u64,
        internal_peak: u64,
        external: u64,
        external_peak: u64,
        reusable: u64,
        reusable_peak: u64,
        purgeable_volatile_pmap: u64,
        purgeable_volatile_resident: u64,
        purgeable_volatile_virtual: u64,
        compressed: u64,
        compressed_peak: u64,
        compressed_lifetime: u64,
        phys_footprint: u64,
        min_address: u64,
        max_address: u64,
        ledger_phys_footprint_peak: i64,
    }
    unsafe extern "C" {
        fn mach_task_self() -> u32;
        fn task_info(task: u32, flavor: i32, info: *mut i32, count: *mut u32) -> i32;
    }
    const TASK_VM_INFO: i32 = 22;
    let mut info = VmInfo::default();
    let mut count = u32::try_from(size_of::<VmInfo>() / 4).unwrap_or(0);
    // SAFETY: `info` is a `task_vm_info` prefix `count` words long, which the kernel fills.
    let kr = unsafe {
        task_info(
            mach_task_self(),
            TASK_VM_INFO,
            (&raw mut info).cast(),
            &raw mut count,
        )
    };
    if kr != 0 {
        return Memory::default();
    }
    Memory {
        resident: info.phys_footprint as f64,
        peak: info.ledger_phys_footprint_peak as f64,
    }
}

#[cfg(not(target_vendor = "apple"))]
pub(crate) fn now() -> Memory {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let field = |name: &str| {
        status
            .lines()
            .find(|line| line.starts_with(name))
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|kb| kb.parse::<f64>().ok())
            .map_or(0.0, |kb| kb * 1024.0)
    };
    Memory {
        resident: field("VmRSS:"),
        peak: field("VmHWM:"),
    }
}
