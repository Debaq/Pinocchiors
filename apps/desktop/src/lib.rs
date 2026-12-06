//! Pinocchio App - Aplicación Tauri para auto-rigging

pub mod android_files;
pub mod animation;
pub mod body_parts;
pub mod cad;
pub mod dwg;
pub mod calibrations;
pub mod bvh;
pub mod hdri;
pub mod http;
pub mod imported_rig;
pub mod lod;
pub mod collab;
pub mod mcp;
pub mod mesh_slot;
pub mod peek;
#[cfg(target_os = "linux")]
pub mod linux_desktop;
pub mod commands;
pub mod placement;
pub mod print_all;
pub mod print_prep;
pub mod articulated;
pub mod bricks;
pub mod print_skin;
pub mod creality;
pub mod printer_control;
pub mod flashforge;
pub mod moonraker;
pub mod printers;
pub mod slicer;
pub mod resin;
pub mod project;
pub mod crease;
pub mod ray_render;
pub mod remesh;
pub mod scan_cloud;
pub mod scanner;
pub mod state;
pub mod sync;
pub mod structure;
pub mod textures;

pub use commands::*;
pub use state::{AppState, SkeletonType};

use tauri::Manager;

/// Ejecuta la aplicación Tauri
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(target_os = "linux")]
    {
        linux_desktop::set_program_name();
        linux_desktop::ensure_desktop_entry();
    }
    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_shell::init());
    // En Android no hay auto-actualización: se instala el APK nuevo
    #[cfg(desktop)]
    let builder = builder
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init());
    // En Android, los archivos del teléfono llegan como content:// (android_files.rs)
    #[cfg(target_os = "android")]
    let builder = builder.plugin(tauri_plugin_fs::init()).plugin(tauri_plugin_pinocchio_android::init());
    builder
        .setup(|app| {
            // Android no define HOME: los datos que se buscan por el entorno
            // (calibraciones, conector, proveedores de IA del chat) van a la carpeta de la app
            #[cfg(target_os = "android")]
            if let Ok(dir) = app.path().app_data_dir() {
                // SAFETY: al arrancar, antes de que algo más lea el entorno
                unsafe {
                    if std::env::var_os("PINOCCHIO_DATA_DIR").is_none() {
                        std::env::set_var("PINOCCHIO_DATA_DIR", &dir);
                    }
                    if std::env::var_os("PINOCCHIO_MCP_LIVE_FILE").is_none() {
                        std::env::set_var("PINOCCHIO_MCP_LIVE_FILE", dir.join("pinocchio").join("mcp-live.json"));
                    }
                }
            }
            // OCCT lee IGES solo desde un archivo: en Android, en la caché de la app
            #[cfg(target_os = "android")]
            if let Ok(dir) = app.path().app_cache_dir() {
                cad_model::occt::set_temp_dir(dir);
            }
            // Inicializar estado
            app.manage(AppState::new());
            app.manage(collab::Collab::default());
            app.manage(textures::TextureWatch::default());
            app.manage(scanner::ScannerHandle::default());
            app.manage(ray_render::RayRender::default());
            app.manage(scan_cloud::CloudEditor::default());
            // Modo en vivo del conector MCP (lo prende la Configuración)
            app.manage(std::sync::Arc::new(mcp::live::Bridge::default()));
            app.manage(std::sync::Arc::new(mcp::chat::Chat::default()));
            app.manage(std::sync::Arc::new(mcp::agent::Agent::default()));
            #[cfg(target_os = "linux")]
            enable_camera(app);
            #[cfg(target_os = "linux")]
            lock_page_zoom(app);
            // Si la interfaz nunca avisa (error al cargar), igual se muestra
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_secs(20));
                show_main_window(&handle);
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            app_ready,
            update_can_install,
            boot_step,
            boot_steps,
            // Import/Export multi-formato
            commands::get_supported_formats,
            commands::import_model,
            peek::peek_model,
            commands::export_model,
            commands::write_render_image,
            enable_webgpu,
            ray_render::ray_render_start,
            ray_render::ray_render_animation_start,
            ray_render::ray_render_status,
            ray_render::ray_render_image,
            ray_render::ray_render_cancel,
            commands::get_mesh_data,
            commands::get_mesh_preview,
            commands::set_mesh_build,
            commands::mesh_edit_ready,
            // Orientación: piso, frente, origen
            placement::get_placement_info,
            placement::apply_placement,
            // Estructura del archivo de origen
            structure::get_scene_structure,
            structure::get_scene_materials,
            structure::set_scene_material,
            structure::set_skin_material,
            structure::add_scene_material,
            structure::remove_scene_material,
            structure::assign_scene_material,
            structure::assign_scene_material_faces,
            structure::get_scene_texture,
            // Editar texturas en otras aplicaciones
            textures::export_texture,
            textures::import_texture,
            textures::clear_texture,
            textures::edit_texture_externally,
            textures::stop_texture_watch,
            // Esqueletos
            commands::list_skeleton_presets,
            commands::select_skeleton,
            commands::apply_rest_pose,
            commands::set_skeleton_bones,
            commands::write_text_file,
            collab::collab_host,
            collab::collab_join,
            collab::collab_leave,
            collab::collab_status,
            collab::collab_send,
            collab::collab_send_light,
            collab::collab_send_project,
            collab::collab_kick,
            collab::collab_rotate_key,
            collab::collab_set_muted,
            collab::collab_set_approval,
            collab::collab_standby,
            collab::collab_promote,
            mcp::clients::mcp_status,
            mcp::clients::mcp_connect,
            mcp::clients::mcp_skill,
            mcp::clients::mcp_download,
            mcp::live::mcp_live_set,
            mcp::live::mcp_live_pause,
            mcp::live::mcp_live_status,
            mcp::live::mcp_live_answer,
            mcp::errors::mcp_errors,
            mcp::errors::mcp_errors_clear,
            mcp::chat::ai_chat_status,
            mcp::chat::ai_chat_send,
            mcp::chat::ai_chat_stop,
            mcp::chat::ai_chat_read_image,
            mcp::agent::ai_providers,
            mcp::agent::ai_provider_save,
            mcp::agent::ai_provider_delete,
            mcp::agent::ai_provider_test,
            mcp::agent::ai_provider_models,
            mcp::chat::ai_chat_reset,
            mcp::chat::ai_chat_compact,
            commands::remove_object,
            commands::remove_scene_node,
            commands::set_scene_node_transform,
            commands::undo_scene_edit,
            project::save_project,
            project::new_project,
            project::open_project,
            project::revert_to_original,
            project::recovery_project_path,
            // Android: traer y sacar archivos del teléfono, proyectos dentro de la app
            android_files::android_import_uri,
            android_files::android_export_begin,
            android_files::android_copy_to_uri,
            android_files::android_output_dir,
            android_files::android_projects_list,
            android_files::android_project_path,
            android_files::android_project_delete,
            android_files::android_share,
            android_files::android_take_opened,
            project::recovery_info,
            project::project_changed,
            project::project_mark_saved,
            project::clear_recovery,
            project::take_snapshot,
            project::swap_snapshot,
            project::drop_snapshot,
            project::clear_snapshots,
            project::object_activate,
            project::object_remove,
            project::object_adopt,
            project::object_mesh_data,
            project::objects_info,
            project::export_objects,
            commands::get_body_plan,
            commands::list_template_shapes,
            commands::new_body_plan,
            commands::select_body_plan,
            commands::get_skeleton_data,
            // Transformación de esqueleto
            commands::transform_skeleton,
            commands::move_bone,
            commands::set_bone_positions,
            commands::auto_fit_skeleton,
            commands::center_bones,
            // Autorig
            commands::run_autorig,
            commands::get_weights_data,
            commands::estimate_bone_influence,
            lod::animation_lod,
            commands::set_vertex_weights,
            commands::get_weight_mirror,
            // Retopología
            commands::run_retopology,
            commands::get_quad_mesh_data,
            remesh::remesh_preview,
            remesh::get_remesh_preview_data,
            remesh::remesh_discard,
            remesh::remesh_apply,
            remesh::remesh_info,
            remesh::remesh_voxel_grid,
            commands::set_active_mesh,
            commands::get_active_mesh,
            // UV / Piel
            commands::get_uv_info,
            commands::run_uv_unwrap,
            commands::unwrap_original_mesh,
            commands::undo_unwrap_original,
            commands::restore_transferred_uvs,
            commands::get_checker_texture,
            commands::get_skin_materials,
            commands::get_skin_texture,
            commands::get_skin_texture_hashes,
            // Reparación
            commands::analyze_mesh,
            commands::repair_mesh,
            commands::undo_repair,
            commands::get_repair_diagnostics,
            // Impresión 3D
            commands::analyze_print3d,
            commands::scale_mesh_for_print,
            commands::undo_print_scale,
            commands::subdivide_mesh,
            commands::export_print3d_piece,
            bricks::bricks_fit_scale,
            bricks::bricks_sizes,
            bricks::bricks_booklet,
            bricks::bricks_best_offset,
            bricks::bricks_plan,
            bricks::bricks_view,
            bricks::bricks_pick,
            bricks::bricks_piece_info,
            bricks::bricks_build,
            bricks::bricks_parts,
            bricks::bricks_parts_csv,
            bricks::bricks_steps,
            bricks::bricks_plates,
            bricks::bricks_fit_strip,
            bricks::bricks_solve_fit,
            bricks::bricks_solve_fit_round,
            bricks::bricks_solve_contour,
            bricks::bricks_fit_check,
            bricks::bricks_open_piece,
            bricks::bricks_return_piece,
            articulated::articulated_suggest_band,
            articulated::articulated_preview_band,
            articulated::articulated_straighten_band,
            articulated::articulated_apply,
            articulated::articulated_bend,
            articulated::articulated_rig,
            articulated::articulated_rig_mesh,
            articulated::articulated_check_pose,
            articulated::articulated_propose,
            print_prep::get_print_presets,
            print_prep::get_fab_tolerances,
            print_prep::export_calibration_model,
            print_prep::print_pieces_view,
            print_skin::skin_library,
            print_skin::skin_preview,
            print_skin::skin_import_image,
            print_skin::skin_remove_image,
            print_skin::skin_zone_get,
            print_skin::skin_zone_faces,
            print_skin::skin_zone_edit,
            print_skin::skin_zone_grow,
            print_skin::skin_zone_invert,
            print_skin::skin_zone_clear,
            print_skin::skin_protect_edit,
            print_skin::skin_protect_holes,
            print_skin::skin_protect_clear,
            print_skin::skin_mask_get,
            print_skin::skin_mask_edit,
            print_skin::skin_mask_clear,
            print_skin::skin_zone_region,
            print_skin::apply_print_skin,
            print_skin::skin_estimate,
            print_skin::skin_preview_mesh,
            print_prep::solve_print_calibration,
            print_prep::check_print_readiness,
            print_prep::suggest_print_orientation,
            print_prep::add_print_joints,
            print_prep::estimate_print_material,
            print_prep::export_print_plates,
            print_all::prepare_for_printing,
            print_prep::preview_print_plates,
            print_prep::preview_print_plate_view,
            slicer::slicer_presets,
            slicer::slicer_config,
            slicer::slice_plate,
            slicer::slice_calibration,
            slicer::calibration_defaults,
            calibrations::calibration_get,
            calibrations::calibration_save,
            calibrations::calibration_clear,
            calibrations::calibration_list,
            slicer::slicer_cancel,
            slicer::slicer_preview,
            slicer::save_gcode,
            resin::resin_presets,
            resin::resin_validate,
            resin::resin_slice,
            resin::resin_tilts,
            resin::resin_layer,
            resin::resin_view,
            resin::save_resin,
            resin::save_resin_probe,
            resin::resin_calibration,
            resin::save_resin_calibration,
            printers::printer_info,
            printers::printer_send,
            printers::printer_status,
            printers::printer_action,
            printers::printer_details,
            printers::printer_control,
            printers::printer_cameras,
            printers::printer_snapshot,
            printer_control::printer_setup_info,
            printer_control::printer_setup_action,
            // Escáneres 3D (Orizon3D)
            scanner::scanner_connect,
            scanner::scanner_disconnect,
            scanner::scanner_status,
            scanner::scanner_set_settings,
            scanner::scanner_set_gain,
            scanner::scanner_preview,
            scanner::scanner_scan,
            scanner::scanner_measure,
            scanner::scanner_record,
            scanner::scanner_create_model,
            scan_cloud::scan_cloud_take,
            scan_cloud::scan_cloud_import,
            scan_cloud::scan_cloud_export,
            scan_cloud::scan_cloud_info,
            scan_cloud::scan_cloud_data,
            scan_cloud::scan_cloud_edit,
            scan_cloud::scan_cloud_edit_selection,
            scan_cloud::scan_cloud_select,
            scan_cloud::scan_cloud_history,
            scan_cloud::scan_cloud_discard,
            scan_cloud::scan_cloud_create_model,
            scan_cloud::scan_cloud_add,
            scan_cloud::scan_cloud_take_set,
            scan_cloud::scan_cloud_take_align,
            scan_cloud::scan_cloud_align_points,
            scan_cloud::scan_cloud_fuse,
            scan_cloud::scan_cloud_reference,
            scan_cloud::scan_cloud_align_reference,
            scan_cloud::scan_cloud_compare,
            scan_cloud::scan_mesh_file,
            // CAD paramétrico y escaneo → CAD
            cad::cad_status,
            cad::cad_new,
            cad::cad_close,
            cad::cad_get_document,
            cad::cad_tabs,
            cad::cad_tab_document,
            cad::cad_cancel,
            cad::cad_tab_raw,
            cad::cad_tabs_sync,
            cad::cad_tabs_merge,
            cad::cad_tab_parts,
            cad::cad_tab_add,
            cad::cad_tab_rename,
            cad::cad_tab_duplicate,
            cad::cad_tab_delete,
            cad::cad_tab_move,
            cad::cad_tab_activate,
            cad::cad_set_document,
            cad::cad_preview,
            cad::cad_evaluate,
            cad::cad_solve_sketch,
            cad::cad_sketch_drag,
            cad::cad_sketch_suggest,
            cad::cad_gear_info,
            cad::cad_gear_design,
            cad::cad_planetary_plan,
            cad::cad_tooth_forms,
            cad::cad_drive_length,
            cad::cad_gear_materials,
            cad::cad_gear_strength,
            cad::cad_gear_block,
            cad::cad_sketch_define,
            cad::cad_sketch_relations,
            cad::cad_vertex_spec,
            cad::cad_eval_expr,
            cad::cad_variables,
            cad::cad_set_variables,
            cad::cad_mesh,
            cad::cad_tool_mesh,
            cad::cad_face_ref,
            cad::cad_face_refs,
            cad::cad_edge_refs,
            cad::cad_edge_ref,
            cad::cad_face_info,
            cad::cad_face_edges,
            cad::cad_feature_faces,
            cad::cad_face_tags,
            cad::cad_resolve_refs,
            cad::cad_sketch_x,
            cad::cad_measure,
            cad::cad_parts_at,
            cad::cad_drawing,
            cad::cad_drawing_info,
            cad::cad_assembly_mesh,
            cad::cad_assembly_faces,
            cad::cad_assembly_connector,
            cad::cad_assembly_connector_at,
            cad::cad_assembly_mate_faces,
            cad::cad_assembly_drag,
            cad::cad_assembly_hole_pattern,
            cad::cad_assembly_fasten,
            cad::cad_assembly_in_context,
            cad::cad_assembly_sweep,
            cad::cad_assembly_first_clash,
            cad::cad_assembly_interference,
            cad::cad_assembly_clearance,
            cad::cad_assembly_suggest,
            cad::cad_assembly_gear_warnings,
            cad::cad_deviation,
            cad::cad_write_text,
            dwg::cad_dwg_to_dxf,
            cad::cad_write_bytes,
            cad::cad_write_pdf,
            cad::cad_export,
            cad::cad_export_print,
            cad::cad_export_tabs,
            cad::cad_export_assembly_animation,
            cad::cad_project_edge,
            cad::cad_project_face,
            cad::cad_project_model,
            cad::cad_project_sketch,
            cad::cad_compare,
            cad::cad_edge_seat,
            cad::cad_library_catalog,
            cad::cad_library_purchased,
            cad::cad_flat_pattern,
            cad::cad_import_step,
            cad::cad_iges_drawing,
            cad::cad_part_to_model,
            cad::cad_scan_pick,
            cad::cad_scan_detect,
            cad::cad_scan_slice,
            cad::cad_scan_add,
            cad::cad_scan_dabs,
            cad::cad_scan_faults,
            cad::cad_scan_seeds_near,
            cad::cad_scan_mold,
            cad::cad_scan_propose,
            cad::cad_scan_apply,
            cad::cad_scan_turned,
            cad::cad_scan_skin,
            cad::cad_scan_use,
            cad::cad_scan_outline,
            cad::cad_mm_per_unit,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

/// Si la actualización se puede instalar sola: en Linux solo la AppImage se
/// reemplaza (el binario suelto se baja a mano); en Windows y macOS, siempre
#[tauri::command]
fn update_can_install() -> bool {
    !cfg!(target_os = "linux") || std::env::var_os("APPIMAGE").is_some()
}

/// La interfaz ya se dibujó: se cierra el splash y aparece la ventana principal
#[tauri::command]
fn app_ready(app: tauri::AppHandle) {
    show_main_window(&app);
}

/// Pasos del arranque que ya cumplió la ventana principal ("ui": empezó a
/// correr la interfaz; "app": quedó armada). Los muestra el splash
static BOOT_STEPS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

#[tauri::command]
fn boot_step(step: String) {
    let mut steps = BOOT_STEPS.lock().unwrap();
    if !steps.contains(&step) {
        steps.push(step);
    }
}

#[tauri::command]
fn boot_steps() -> Vec<String> {
    BOOT_STEPS.lock().unwrap().clone()
}

/// Una sola vez: las siguientes llamadas no encuentran el splash y no hacen nada
fn show_main_window(app: &tauri::AppHandle) {
    let Some(splash) = app.get_webview_window("splash") else {
        return;
    };
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.show();
        let _ = main.set_focus();
    }
    let _ = splash.close();
}

/// Aceleración GPU (opción experimental del visor, PLAN_RENDIMIENTO R12):
/// enciende WebGPU en el WebView de esta ventana. En Linux, WebKitGTK (2.42 o
/// más nuevo) lo trae como función experimental apagada; la interfaz recarga
/// después para que aparezca. En Windows (WebView2) y macOS ya viene encendido.
/// Devuelve si quedó encendido.
#[tauri::command]
async fn enable_webgpu(window: tauri::WebviewWindow) -> bool {
    #[cfg(target_os = "linux")]
    {
        let (tx, rx) = std::sync::mpsc::channel();
        let sent = window.with_webview(move |webview| {
            let _ = tx.send(linux_enable_webgpu(&webview.inner()));
        });
        if sent.is_err() {
            return false;
        }
        tauri::async_runtime::spawn_blocking(move || rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap_or(false))
            .await
            .unwrap_or(false)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = window;
        true
    }
}

/// Las funciones de WebKitGTK para encender funciones experimentales llegaron
/// en la 2.42 y los enlaces de Rust que usa la app son anteriores: se buscan al
/// correr (con un WebKitGTK más viejo no están y no pasa nada)
#[cfg(target_os = "linux")]
fn linux_enable_webgpu(view: &webkit2gtk::WebView) -> bool {
    use std::ffi::{CStr, c_char, c_int, c_void};
    use webkit2gtk::WebViewExt;
    use webkit2gtk::glib::object::ObjectType;
    unsafe extern "C" {
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    }
    // RTLD_DEFAULT: lo ya cargado en el proceso (WebKitGTK lo está)
    let find = |name: &CStr| unsafe { dlsym(std::ptr::null_mut(), name.as_ptr()) };
    let all = find(c"webkit_settings_get_all_features");
    let len = find(c"webkit_feature_list_get_length");
    let get = find(c"webkit_feature_list_get");
    let ident = find(c"webkit_feature_get_identifier");
    let set = find(c"webkit_settings_set_feature_enabled");
    let unref = find(c"webkit_feature_list_unref");
    if [all, len, get, ident, set, unref].iter().any(|p| p.is_null()) {
        return false;
    }
    let Some(settings) = WebViewExt::settings(view) else { return false };
    unsafe {
        let all: unsafe extern "C" fn() -> *mut c_void = std::mem::transmute(all);
        let len: unsafe extern "C" fn(*mut c_void) -> usize = std::mem::transmute(len);
        let get: unsafe extern "C" fn(*mut c_void, usize) -> *mut c_void = std::mem::transmute(get);
        let ident: unsafe extern "C" fn(*mut c_void) -> *const c_char = std::mem::transmute(ident);
        let set: unsafe extern "C" fn(*mut c_void, *mut c_void, c_int) = std::mem::transmute(set);
        let unref: unsafe extern "C" fn(*mut c_void) = std::mem::transmute(unref);
        let list = all();
        if list.is_null() {
            return false;
        }
        let mut found = false;
        for i in 0..len(list) {
            let feature = get(list, i);
            if feature.is_null() {
                continue;
            }
            let id = ident(feature);
            if id.is_null() {
                continue;
            }
            let id = CStr::from_ptr(id).to_string_lossy();
            if id == "WebGPU" || id == "WebGPUEnabled" {
                set(settings.as_ptr() as *mut c_void, feature, 1);
                found = true;
            }
        }
        unref(list);
        found
    }
}

/// WebKitGTK trae la cámara apagada y niega los permisos que nadie atiende:
/// se enciende y se acepta el pedido de la cámara (captura de movimiento)
#[cfg(target_os = "linux")]
fn enable_camera(app: &tauri::App) {
    use webkit2gtk::glib::prelude::*;
    use webkit2gtk::{PermissionRequestExt, SettingsExt, UserMediaPermissionRequest, WebViewExt};
    for window in app.webview_windows().values() {
        let _ = window.with_webview(|webview| {
            let view = webview.inner();
            if let Some(settings) = WebViewExt::settings(&view) {
                settings.set_enable_media_stream(true);
            }
            view.connect_permission_request(|_, request| {
                if request.is::<UserMediaPermissionRequest>() {
                    request.allow();
                    true
                } else {
                    false
                }
            });
        });
    }
}

/// El pellizco del touchpad y Ctrl + rueda hacen zoom de toda la página en
/// WebKitGTK: se vuelve siempre a 100 %
#[cfg(target_os = "linux")]
#[allow(deprecated)]
fn lock_page_zoom(app: &tauri::App) {
    use gtk::prelude::WidgetExt;
    use webkit2gtk::glib::prelude::*;
    use webkit2gtk::WebViewExt;
    for window in app.webview_windows().values() {
        let _ = window.with_webview(|webview| {
            let view = webview.inner();
            // El pellizco del touchpad llega como evento de GDK y WebKit lo
            // aplica a la escala de la página: se corta y se reenvía a la web
            // como rueda con Ctrl, que es lo que entienden los visores
            let last = std::rc::Rc::new(std::cell::Cell::new(1.0_f64));
            view.connect_event(move |view, event| {
                let Some(pinch) = event.downcast_ref::<gtk::gdk::EventTouchpadPinch>() else {
                    return webkit2gtk::glib::Propagation::Proceed;
                };
                let raw: &gtk::gdk::ffi::GdkEventTouchpadPinch = pinch.as_ref();
                // fase 0 = comienzo: la escala vuelve a partir de 1
                if raw.phase == 0 {
                    last.set(1.0);
                }
                let scale = pinch.scale();
                if raw.phase == 1 && scale > 0.0 && last.get() > 0.0 {
                    let delta = -(scale / last.get()).ln() * 1000.0;
                    let (x, y) = pinch.position();
                    let js = format!(
                        "(()=>{{const t=document.elementFromPoint({x},{y})||document.body;\
                         t.dispatchEvent(new WheelEvent('wheel',{{bubbles:true,cancelable:true,ctrlKey:true,\
                         clientX:{x},clientY:{y},deltaY:{delta}}}));}})()"
                    );
                    view.run_javascript(&js, None::<&gtk::gio::Cancellable>, |_| {});
                }
                last.set(scale);
                webkit2gtk::glib::Propagation::Stop
            });
            view.connect_notify_local(Some("zoom-level"), |view, _| {
                if (view.zoom_level() - 1.0).abs() > f64::EPSILON {
                    view.set_zoom_level(1.0);
                }
            });
        });
    }
}
