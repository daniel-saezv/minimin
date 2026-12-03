use tauri::{PhysicalPosition, WebviewWindow};

/// Margen respecto al borde derecho de la pantalla, en píxeles lógicos.
const MARGIN: f64 = 24.0;

/// Coloca a Coma en la esquina inferior derecha del área útil del monitor
/// principal, apoyada sobre la barra de tareas sin taparla.
pub fn bottom_right(win: &WebviewWindow) -> tauri::Result<()> {
    let monitor = match win.primary_monitor()? {
        Some(m) => m,
        None => match win.current_monitor()? {
            Some(m) => m,
            None => return Ok(()),
        },
    };
    let area = monitor.work_area();
    let size = win.outer_size()?;
    let margin = (MARGIN * monitor.scale_factor()).round() as i32;

    let x = area.position.x + area.size.width as i32 - size.width as i32 - margin;
    let y = area.position.y + area.size.height as i32 - size.height as i32;
    win.set_position(PhysicalPosition::new(x, y))
}
