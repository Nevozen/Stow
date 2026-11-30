use std::{
    fs::OpenOptions,
    hash::{DefaultHasher, Hash, Hasher},
    io::{self, Read, Write},
    os::windows::fs::OpenOptionsExt,
    ptr,
    sync::Arc,
    time::Duration,
};

use tauri::{AppHandle, Emitter, Manager, UserAttentionType};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::windows::named_pipe::{NamedPipeServer, ServerOptions},
    sync::Semaphore,
    time::timeout,
};
use windows_sys::Win32::{
    Foundation::LocalFree, Security::SECURITY_ATTRIBUTES,
    Storage::FileSystem::SECURITY_IDENTIFICATION,
};

#[link(name = "advapi32")]
unsafe extern "system" {
    #[link_name = "ConvertStringSecurityDescriptorToSecurityDescriptorW"]
    fn convert_sddl(
        text: *const u16,
        revision: u32,
        descriptor: *mut *mut std::ffi::c_void,
        size: *mut u32,
    ) -> i32;
}

use super::{Browser, Event, Reply, Request};
use crate::fault::{Fault, Result};

/// Extension origins allowed to start the native host: the unpacked
/// companion (its ID comes from the manifest key). Add store-assigned IDs
/// here once the companion is published.
pub const ORIGINS: &[&str] = &["chrome-extension://emlcbknngipddjejmjecjlnfmihoekga/"];
const MAX_FRAME: usize = 16 * 1024;
const IO_TIMEOUT: Duration = Duration::from_secs(8);

fn pipe_name() -> Option<String> {
    #[cfg(debug_assertions)]
    let test_directory = std::env::var_os("STOW_TEST_DATA_DIR");
    #[cfg(not(debug_assertions))]
    let test_directory = None;
    let directory = test_directory.or_else(|| std::env::var_os("LOCALAPPDATA"))?;
    let mut hash = DefaultHasher::new();
    directory.hash(&mut hash);
    Some(format!(
        r"\\.\pipe\com.nevozen.stow.browser.v1.{:016x}",
        hash.finish()
    ))
}

pub fn run_if_native_host() -> bool {
    let Some(arg) = std::env::args_os()
        .nth(1)
        .and_then(|arg| arg.into_string().ok())
    else {
        return false;
    };
    if !arg.starts_with("chrome-extension://") {
        return false;
    }
    if ORIGINS.contains(&arg.as_str()) {
        let _ = relay();
    }
    true
}

fn relay() -> io::Result<()> {
    let name = pipe_name().ok_or(io::ErrorKind::NotFound)?;
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let Ok(mut pipe) = OpenOptions::new()
        .read(true)
        .write(true)
        .security_qos_flags(SECURITY_IDENTIFICATION)
        .open(name)
    else {
        return write_frame(&mut output, b"\"leave\"");
    };
    while let Ok(frame) = read_frame(&mut input) {
        write_frame(&mut pipe, &frame)?;
        let reply = read_frame(&mut pipe)?;
        write_frame(&mut output, &reply)?;
        if matches!(
            reply.as_slice(),
            b"\"leave\""
                | b"\"done\""
                | b"\"ready\""
                | b"\"watching\""
                | b"\"busy\""
                | b"\"catching\""
                | b"\"release\""
        ) {
            break;
        }
    }
    Ok(())
}

fn read_frame(reader: &mut impl Read) -> io::Result<Vec<u8>> {
    let mut length = [0; 4];
    reader.read_exact(&mut length)?;
    let mut body = vec![0; frame_length(length)?];
    reader.read_exact(&mut body)?;
    Ok(body)
}

fn frame_length(length: [u8; 4]) -> io::Result<usize> {
    let length = u32::from_le_bytes(length) as usize;
    if !(1..=MAX_FRAME).contains(&length) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(length)
}

fn write_frame(writer: &mut impl Write, body: &[u8]) -> io::Result<()> {
    writer.write_all(&(body.len() as u32).to_le_bytes())?;
    writer.write_all(body)?;
    writer.flush()
}

fn server(name: &str, first: bool) -> io::Result<NamedPipeServer> {
    // Restrict the duplex pipe to its owner, and do not accept remotely forwarded pipes.
    let sddl: Vec<u16> = "D:P(A;;GA;;;OW)\0".encode_utf16().collect();
    let mut descriptor = ptr::null_mut();
    // SAFETY: the descriptor is allocated by Windows and valid until LocalFree.
    unsafe {
        if convert_sddl(sddl.as_ptr(), 1, &mut descriptor, ptr::null_mut()) == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut attrs = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let pipe = ServerOptions::new()
            .first_pipe_instance(first)
            .reject_remote_clients(true)
            .create_with_security_attributes_raw(name, ptr::from_mut(&mut attrs).cast());
        LocalFree(descriptor);
        pipe
    }
}

pub fn start(app: &AppHandle, bridge: Arc<Browser>) -> Result<Arc<Browser>> {
    let name = pipe_name().ok_or(Fault::BROWSER_BRIDGE)?;
    let handle = tauri::async_runtime::handle();
    let first = {
        let _runtime = handle.inner().enter();
        server(&name, true).map_err(|_| Fault::BROWSER_BRIDGE)?
    };
    let listener = Arc::clone(&bridge);
    let app = app.clone();
    handle.spawn(async move {
        let mut incoming = first;
        let connections = Arc::new(Semaphore::new(16));
        while incoming.connect().await.is_ok() {
            let Ok(next) = server(&name, false) else {
                break;
            };
            let connection = std::mem::replace(&mut incoming, next);
            if let Ok(permit) = Arc::clone(&connections).try_acquire_owned() {
                let bridge = Arc::clone(&listener);
                let app = app.clone();
                tauri::async_runtime::spawn(async move {
                    let _permit = permit;
                    let _ = accept(connection, &bridge, &app).await;
                });
            }
        }
    });
    Ok(bridge)
}

async fn receive(pipe: &mut NamedPipeServer) -> io::Result<Request> {
    timeout(IO_TIMEOUT, async {
        let mut length = [0; 4];
        pipe.read_exact(&mut length).await?;
        let mut body = vec![0; frame_length(length)?];
        pipe.read_exact(&mut body).await?;
        Ok(serde_json::from_slice(&body)?)
    })
    .await?
}

async fn respond(pipe: &mut NamedPipeServer, reply: Reply) -> io::Result<()> {
    let body = serde_json::to_vec(&reply)?;
    timeout(IO_TIMEOUT, async {
        pipe.write_u32_le(body.len() as u32).await?;
        pipe.write_all(&body).await
    })
    .await?
}

async fn accept(
    mut pipe: NamedPipeServer,
    bridge: &Arc<Browser>,
    app: &AppHandle,
) -> io::Result<()> {
    let request = receive(&mut pipe).await?;
    bridge.mark_seen();
    match request {
        Request::Status => return respond(&mut pipe, bridge.status()).await,
        Request::Probe if bridge.probe() => {}
        _ => return respond(&mut pipe, Reply::Leave).await,
    }
    respond(&mut pipe, Reply::Match).await?;
    let Request::Claim { origins } = receive(&mut pipe).await? else {
        return respond(&mut pipe, Reply::Leave).await;
    };
    let Some(id) = bridge.claim(&origins).ok().flatten() else {
        return respond(&mut pipe, Reply::Leave).await;
    };
    let result = conversation(&mut pipe, bridge, app, &id).await;
    bridge.disconnect(&id);
    let _ = app.emit_to("main", "stow-browser-dismissed", &id);
    result
}

async fn conversation(
    pipe: &mut NamedPipeServer,
    bridge: &Arc<Browser>,
    app: &AppHandle,
    id: &str,
) -> io::Result<()> {
    respond(pipe, Reply::Hold).await?;
    loop {
        let request = receive(pipe).await?;
        let (reply, event) = bridge.message(id, request).unwrap_or((Reply::Leave, None));
        match event {
            Some(Event::Prompt(prompt)) => {
                // A window that isn't open yet reads pending prompts once it loads.
                let _ = app.emit_to("main", "stow-browser-prompt", prompt);
                crate::lifecycle::show_main_window(app);
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.request_user_attention(Some(UserAttentionType::Informational));
                }
            }
            Some(Event::Saved(saved)) => {
                let _ = app.emit_to("main", "stow-browser-saved", saved);
            }
            None => {}
        }
        respond(pipe, reply).await?;
        if matches!(reply, Reply::Leave | Reply::Done | Reply::Release) {
            return Ok(());
        }
    }
}
