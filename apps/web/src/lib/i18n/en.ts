import type { Catalog } from "../i18n";
import { enShell } from "./en.shell.ts";
import { en_layout1 } from "./en.layout1.ts";
import { en_layout2 } from "./en.layout2.ts";
import { en_ui_steps } from "./en.ui_steps.ts";
import { en_panels1 } from "./en.panels1.ts";
import { en_panels2 } from "./en.panels2.ts";
import { en_lib1 } from "./en.lib1.ts";
import { en_lib2 } from "./en.lib2.ts";
import { en_app } from "./en.app.ts";
import { en_settings } from "./en.settings.ts";
import { enFixes } from "./en.fixes.ts";
import { en_render } from "./en.render.ts";
import { en_hints } from "./en.hints.ts";
import { en_print } from "./en.print.ts";
import { en_resin } from "./en.resin.ts";
import { en_printers } from "./en.printers.ts";
import { en_calibration } from "./en.calibration.ts";
import { en_library } from "./en.library.ts";
import { en_assembly } from "./en.assembly.ts";
import { en_articulated } from "./en.articulated.ts";
import { en_bricks } from "./en.bricks.ts";
import { en_printersetup } from "./en.printersetup.ts";

/**
 * Inglés: clave = texto en español tal cual está en el código. Un archivo por
 * zona (en.<zona>.ts) para que se trabajen sin pisarse
 */
export const en: Catalog = { ...enShell, ...en_layout1, ...en_layout2, ...en_ui_steps, ...en_panels1, ...en_panels2, ...en_lib1, ...en_lib2, ...en_app, ...en_settings, ...enFixes, ...en_render, ...en_hints, ...en_print, ...en_resin, ...en_printers, ...en_calibration, ...en_library, ...en_assembly, ...en_articulated, ...en_bricks, ...en_printersetup };
