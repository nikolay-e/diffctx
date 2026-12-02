#![allow(unsafe_code)]

//! A job object Windows closes with the process kills the git children in it (fj#213).

use std::{os::windows::io::AsRawHandle, process::Child, sync::OnceLock};

use windows_sys::Win32::System::JobObjects as jo;

// The handle as an integer, so the static is `Sync`; never closed. A failed call makes the rest no-ops.
static JOB: OnceLock<usize> = OnceLock::new();

fn create() -> usize {
    let limits = jo::JOBOBJECT_EXTENDED_LIMIT_INFORMATION {
        BasicLimitInformation: jo::JOBOBJECT_BASIC_LIMIT_INFORMATION {
            LimitFlags: jo::JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: an unnamed job; `limits` is the struct its information class names.
    unsafe {
        let job = jo::CreateJobObjectW(std::ptr::null(), std::ptr::null());
        let info = (&raw const limits).cast();
        let class = jo::JobObjectExtendedLimitInformation;
        jo::SetInformationJobObject(job, class, info, size_of_val(&limits) as u32);
        job as usize
    }
}

pub(super) fn adopt(child: &Child) {
    // SAFETY: the job is never closed and `child` owns its process handle.
    unsafe { jo::AssignProcessToJobObject(*JOB.get_or_init(create) as _, child.as_raw_handle()) };
}
