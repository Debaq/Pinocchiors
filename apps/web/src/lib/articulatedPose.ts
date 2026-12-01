/**
 * Articulados (PLAN_ARTICULADOS A4): pose de las piezas armadas. Cada articulación gira la pieza
 * que cuelga (y todo lo que cuelga de ella) alrededor de su centro; los pasadores siguen a la pieza
 * de la que dependen. Todo en coordenadas de la malla (escena).
 */
import * as THREE from "three";
import type { MechanismKind } from "./articulated";

export type V3 = [number, number, number];

export interface RigJoint {
  kind: MechanismKind;
  parent: number;
  child: number;
  pivot: V3;
  /** Del cuerpo hacia la parte que cuelga */
  axis: V3;
  /** Eje de la bisagra (o lado de referencia en la rótula) */
  side: V3;
  /** Piezas sueltas de esta articulación (el pasador) */
  pins?: number[];
}

export interface RigView {
  labels: string[];
  /** Pieza de la que depende cada pasador (`null` en las demás) */
  owner: (number | null)[];
  joints: RigJoint[];
}

/** Orientación de los ejes de una articulación en reposo: X = `side`, Z = `axis` */
export function jointFrame(j: RigJoint): THREE.Quaternion {
  const z = new THREE.Vector3(...j.axis).normalize();
  const x = new THREE.Vector3(...j.side).normalize();
  const y = new THREE.Vector3().crossVectors(z, x).normalize();
  x.crossVectors(y, z).normalize();
  return new THREE.Quaternion().setFromRotationMatrix(new THREE.Matrix4().makeBasis(x, y, z));
}

/**
 * Matriz de cada pieza: el cuerpo (y lo que no cuelga de nadie) queda quieto; la que cuelga de una
 * articulación = la de su madre · giro de la articulación alrededor de su centro. `turns[j]` es el
 * giro de la articulación j en el espacio de reposo (identidad = como se armó). Las articulaciones
 * vienen en orden: la madre siempre se resuelve antes
 */
export function poseMatrices(rig: RigView, turns: THREE.Quaternion[]): THREE.Matrix4[] {
  const n = rig.labels.length;
  const out: THREE.Matrix4[] = Array.from({ length: n }, () => new THREE.Matrix4());
  rig.joints.forEach((j, k) => {
    const p = new THREE.Vector3(...j.pivot);
    const turn = new THREE.Matrix4().makeRotationFromQuaternion(turns[k] ?? new THREE.Quaternion());
    const local = new THREE.Matrix4().makeTranslation(p.x, p.y, p.z).multiply(turn).multiply(new THREE.Matrix4().makeTranslation(-p.x, -p.y, -p.z));
    out[j.child] = out[j.parent].clone().multiply(local);
  });
  rig.owner.forEach((o, i) => {
    if (o !== null && o !== undefined) out[i] = out[o].clone();
  });
  return out;
}

/** Dónde va la manija de una articulación en la pose: su centro movido y sus ejes girados */
export function gizmoPlacement(rig: RigView, turns: THREE.Quaternion[], joint: number, matrices: THREE.Matrix4[]) {
  const j = rig.joints[joint];
  const parent = matrices[j.parent];
  const position = new THREE.Vector3(...j.pivot).applyMatrix4(parent);
  const parentRot = new THREE.Quaternion().setFromRotationMatrix(new THREE.Matrix4().extractRotation(parent));
  const q = parentRot.multiply(turns[joint] ?? new THREE.Quaternion()).multiply(jointFrame(j));
  return { position: position.toArray() as V3, quaternion: [q.x, q.y, q.z, q.w] as [number, number, number, number] };
}

/** Giro de la articulación que corresponde a la manija orientada así (inversa de `gizmoPlacement`) */
export function turnFromGizmo(rig: RigView, joint: number, matrices: THREE.Matrix4[], gizmo: [number, number, number, number]): THREE.Quaternion {
  const j = rig.joints[joint];
  const parentRot = new THREE.Quaternion().setFromRotationMatrix(new THREE.Matrix4().extractRotation(matrices[j.parent]));
  return parentRot.invert().multiply(new THREE.Quaternion(...gizmo)).multiply(jointFrame(j).invert());
}

/** Lee las piezas que manda `articulated_rig_mesh` */
export function decodeRigMesh(buffer: ArrayBuffer): { positions: Float32Array; indices: Uint32Array }[] {
  const view = new DataView(buffer);
  let offset = 0;
  const u32 = () => {
    const v = view.getUint32(offset, true);
    offset += 4;
    return v;
  };
  const count = u32();
  const out: { positions: Float32Array; indices: Uint32Array }[] = [];
  for (let i = 0; i < count; i++) {
    const nv = u32();
    const nt = u32();
    // Copias: el búfer no siempre viene alineado a 4 en cada pieza
    const positions = new Float32Array(buffer.slice(offset, offset + nv * 12));
    offset += nv * 12;
    const indices = new Uint32Array(buffer.slice(offset, offset + nt * 12));
    offset += nt * 12;
    out.push({ positions, indices });
  }
  return out;
}
