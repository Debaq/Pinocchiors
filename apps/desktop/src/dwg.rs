//! DWG → DXF con un conversor instalado en el equipo. DWG es un formato
//! cerrado: la app no lo lee sola. Se usa ODA File Converter (gratis, para
//! Windows, macOS y Linux) o `dwg2dxf` de LibreDWG, el que esté.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use tauri::ipc::Response;

/// El DWG viaja crudo en el cuerpo; devuelve los bytes del DXF.
#[tauri::command]
pub async fn cad_dwg_to_dxf(request: tauri::ipc::Request<'_>) -> Result<Response, String> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err("Falta el DWG".to_string());
    };
    let bytes = bytes.clone();
    tauri::async_runtime::spawn_blocking(move || dwg_to_dxf(&bytes))
        .await
        .map_err(|e| e.to_string())?
        .map(Response::new)
}

/// Un programa con ese nombre en el PATH.
fn in_path(name: &str) -> Option<PathBuf> {
    let names: Vec<String> = if cfg!(windows) { vec![format!("{name}.exe"), name.to_string()] } else { vec![name.to_string()] };
    std::env::split_paths(&std::env::var_os("PATH")?)
        .flat_map(|dir| names.iter().map(move |n| dir.join(n)))
        .find(|p| p.is_file())
}

/// Las carpetas que empiezan con `prefix` dentro de `dir`, la versión más nueva primero.
fn versions(dir: &Path, prefix: &str) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(prefix)))
        .collect();
    out.sort();
    out.reverse();
    out
}

/// ODA File Converter: en el PATH o donde lo deja su instalador.
fn find_oda() -> Option<PathBuf> {
    if let Some(p) = in_path("ODAFileConverter") {
        return Some(p);
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    if cfg!(target_os = "windows") {
        for var in ["ProgramFiles", "ProgramFiles(x86)"] {
            if let Some(base) = std::env::var_os(var) {
                for dir in versions(&Path::new(&base).join("ODA"), "ODAFileConverter") {
                    candidates.push(dir.join("ODAFileConverter.exe"));
                }
            }
        }
    } else if cfg!(target_os = "macos") {
        candidates.push("/Applications/ODAFileConverter.app/Contents/MacOS/ODAFileConverter".into());
    } else {
        candidates.push("/usr/bin/ODAFileConverter".into());
        candidates.push("/usr/local/bin/ODAFileConverter".into());
        for dir in versions(Path::new("/opt"), "ODAFileConverter") {
            candidates.push(dir.join("ODAFileConverter"));
        }
    }
    candidates.into_iter().find(|p| p.is_file())
}

/// El primer .dxf de una carpeta.
fn first_dxf(dir: &Path) -> Option<PathBuf> {
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|p| p.extension().and_then(|x| x.to_str()).is_some_and(|x| x.eq_ignore_ascii_case("dxf")))
}

/// Sin ventana de consola en Windows.
fn quiet(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped())
}

/// Carpeta temporal que se borra al terminar.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Result<Self, String> {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("pinocchio-dwg-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).map_err(|e| format!("No se pudo crear una carpeta temporal: {e}"))?;
        Ok(Self(dir))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Convierte el DWG con el primer conversor que funcione.
pub fn dwg_to_dxf(bytes: &[u8]) -> Result<Vec<u8>, String> {
    if bytes.len() < 6 || !bytes.starts_with(b"AC10") {
        return Err("No parece un DWG".to_string());
    }
    let oda = find_oda();
    let libredwg = in_path("dwg2dxf");
    if oda.is_none() && libredwg.is_none() {
        return Err(
            "Para abrir DWG hace falta un conversor gratuito instalado: ODA File Converter (opendesign.com) o LibreDWG (dwg2dxf). También se puede guardar como DXF desde el programa de dibujo."
                .to_string(),
        );
    }
    let tmp = TempDir::new()?;
    let (input, output) = (tmp.0.join("entrada"), tmp.0.join("salida"));
    for d in [&input, &output] {
        std::fs::create_dir_all(d).map_err(|e| format!("No se pudo crear una carpeta temporal: {e}"))?;
    }
    let src = input.join("dibujo.dwg");
    std::fs::write(&src, bytes).map_err(|e| format!("No se pudo escribir el DWG temporal: {e}"))?;
    let mut errors = Vec::new();
    if let Some(oda) = oda {
        // Carpeta de entrada, de salida, versión, tipo, sin subcarpetas, sin auditar, filtro
        let mut cmd = Command::new(&oda);
        cmd.arg(&input).arg(&output).args(["ACAD2018", "DXF", "0", "0", "*.dwg"]);
        // Es una aplicación Qt: sin pantalla no abre ventana
        if cfg!(target_os = "linux") {
            cmd.env("QT_QPA_PLATFORM", "offscreen");
        }
        match quiet(&mut cmd).output() {
            Ok(out) => match first_dxf(&output) {
                Some(dxf) => return std::fs::read(dxf).map_err(|e| e.to_string()),
                None => errors.push(format!("ODA File Converter no generó el DXF ({})", String::from_utf8_lossy(&out.stderr).trim())),
            },
            Err(e) => errors.push(format!("No se pudo ejecutar ODA File Converter: {e}")),
        }
    }
    if let Some(conv) = libredwg {
        let dxf = output.join("dibujo.dxf");
        match quiet(Command::new(&conv).arg("-y").arg("-o").arg(&dxf).arg(&src)).output() {
            Ok(_) if dxf.is_file() => return std::fs::read(dxf).map_err(|e| e.to_string()),
            Ok(out) => errors.push(format!("dwg2dxf no generó el DXF ({})", String::from_utf8_lossy(&out.stderr).trim())),
            Err(e) => errors.push(format!("No se pudo ejecutar dwg2dxf: {e}")),
        }
    }
    Err(errors.join(" · "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rechaza_lo_que_no_es_dwg() {
        assert!(dwg_to_dxf(b"0\nSECTION\n").unwrap_err().contains("DWG"));
    }

    #[test]
    fn primer_dxf_de_la_carpeta() {
        let dir = TempDir::new().unwrap();
        std::fs::write(dir.0.join("a.txt"), "x").unwrap();
        std::fs::write(dir.0.join("B.DXF"), "x").unwrap();
        assert_eq!(first_dxf(&dir.0).unwrap().file_name().unwrap(), "B.DXF");
    }
}
