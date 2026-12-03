//! Windows: mete llama-server en un "job" que se cierra con Minimin. Si Minimin
//! muere de golpe (p. ej. "Finalizar tarea"), Windows mata también el motor y
//! no queda un proceso huérfano ocupando memoria.

use std::os::windows::io::AsRawHandle;
use std::process::Child;
use std::sync::OnceLock;

use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};

/// El handle del job se guarda como número: nunca se cierra a mano, lo cierra
/// Windows al terminar Minimin, y eso mata a los procesos de dentro.
static JOB: OnceLock<Option<isize>> = OnceLock::new();

fn job() -> Option<HANDLE> {
    let raw = JOB.get_or_init(|| unsafe {
        let job = CreateJobObjectW(None, None).ok()?;
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const core::ffi::c_void,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
        .ok()?;
        Some(job.0 as isize)
    });
    raw.map(|h| HANDLE(h as *mut core::ffi::c_void))
}

pub fn tie_to_app(child: &Child) {
    let Some(job) = job() else {
        eprintln!("no se pudo crear el job de Windows para llama-server");
        return;
    };
    let process = HANDLE(child.as_raw_handle());
    if let Err(e) = unsafe { AssignProcessToJobObject(job, process) } {
        eprintln!("no se pudo atar llama-server a Minimin: {e}");
    }
}
