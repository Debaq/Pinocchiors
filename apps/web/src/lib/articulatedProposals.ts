/**
 * Articulados (PLAN_ARTICULADOS A5): propuestas de articulaciones desde el esqueleto y poses del
 * esqueleto llevadas a las piezas armadas. Todo en coordenadas de la malla (escena).
 */
import * as THREE from "three";
import type { Quat } from "./animation";
import type { MechanismKind } from "./articulated";
import { analyzeBody, type SkeletonBone } from "./presetAnimations";

export type V3 = [number, number, number];

/** Una articulación propuesta sobre un hueso */
export interface JointProposal {
  /** Articulación del esqueleto donde va: gira lo que cuelga de ella */
  bone: number;
  /** Primera articulación hija: su tramo queda en la pieza que cuelga */
  childBone: number;
  /** El hueso, de la articulación a la hija; la franja se prueba en estas fracciones, en orden */
  from: V3;
  to: V3;
  starts: number[];
  kind: MechanismKind;
  /** Bisagra: eje que conviene (de lado a lado de la pata, según cómo dobla) */
  hingeAxis?: V3;
}

const FINGER = /finger|thumb|index|middle|ring|pinky|digit|dedo|pulgar|meñique|toe/i;

const v = (a: V3) => new THREE.Vector3(...a);

/**
 * Dónde conviene poner articulaciones: en patas, brazos y alas, rótula en la base y bisagra en las
 * del medio; en colas, tentáculos y trompas, eslabones en cada una; en la cabeza, rótula en su
 * base. Dedos y puntas, no (no cabe el mecanismo)
 */
export function proposeJoints(bones: SkeletonBone[]): JointProposal[] {
  const body = analyzeBody(bones);
  if (!body) return [];
  const pos = (i: number) => bones[i].position as V3;
  const out: JointProposal[] = [];
  const add = (j: number[], k: number, kind: MechanismKind, starts: number[], hingeAxis?: V3) =>
    out.push({ bone: j[k], childBone: j[k + 1], from: pos(j[k]), to: pos(j[k + 1]), starts, kind, hingeAxis });
  for (const chain of body.chains) {
    const j = chain.joints;
    if (j.length < 2 || j.some((b) => FINGER.test(bones[b].name))) continue;
    switch (chain.kind) {
      case "leg":
      case "arm":
      case "wing": {
        // La base suele estar metida en el cuerpo: se prueba bajando por el hueso
        add(j, 0, "ball", [0, 0.12, 0.25, 0.4]);
        for (let k = 1; k + 1 < j.length; k++) {
          const din = v(pos(j[k])).sub(v(pos(j[k - 1])));
          const dout = v(pos(j[k + 1])).sub(v(pos(j[k])));
          const bend = new THREE.Vector3().crossVectors(din, dout);
          const axis = bend.length() > 0.05 * din.length() * dout.length() ? bend.normalize() : v(body.right as V3).normalize();
          add(j, k, "hinge", [0, 0.1, 0.2, 0.3], axis.toArray() as V3);
        }
        break;
      }
      case "tail":
      case "tentacle":
      case "trunk":
        for (let k = 0; k + 1 < j.length; k++) add(j, k, "link", [0, 0.15, 0.3]);
        break;
      case "head":
        add(j, 0, "ball", [0, 0.15, 0.3]);
        break;
    }
  }
  return out;
}

/** Giro del eje automático de la bisagra (el X del modelo, perpendicular a la franja) hasta `axis`, en grados */
export function hingeTurnDeg(normal: V3, axis: V3): number {
  const n = v(normal).normalize();
  const project = (a: THREE.Vector3) => a.clone().sub(n.clone().multiplyScalar(a.dot(n)));
  let x = project(new THREE.Vector3(1, 0, 0));
  if (x.length() < 0.5) x = project(new THREE.Vector3(0, 1, 0));
  x.normalize();
  const y = new THREE.Vector3().crossVectors(n, x);
  const a = project(v(axis));
  return (Math.atan2(a.dot(y), a.dot(x)) * 180) / Math.PI;
}

/** Giro en el mundo de cada tramo del esqueleto con la pose (misma cinemática que `jointPositions`) */
export function boneWorldRotations(bones: SkeletonBone[], rotations: Map<number, Quat>): THREE.Quaternion[] {
  const world: THREE.Quaternion[] = bones.map(() => new THREE.Quaternion());
  const visit = (b: number) => {
    const p = bones[b].parent;
    if (p === null) world[b] = new THREE.Quaternion(...(rotations.get(b) ?? [0, 0, 0, 1]));
    else {
      // El giro de la raíz va a su propio hueso; el de otra articulación, a los de sus hijos
      const q = bones[p].parent === null ? new THREE.Quaternion() : new THREE.Quaternion(...(rotations.get(p) ?? [0, 0, 0, 1]));
      world[b] = world[p].clone().multiply(q);
    }
    bones.forEach((c, i) => c.parent === b && visit(i));
  };
  bones.forEach((b, i) => b.parent === null && visit(i));
  return world;
}

/**
 * Giro de cada articulación armada para una pose del esqueleto. Cada pieza sigue a su tramo: el
 * cuerpo, a la raíz; la que cuelga de una articulación pegada a un hueso, al tramo de su hija. Las
 * articulaciones que no salieron del esqueleto quedan quietas respecto de su madre
 */
export function poseTurns(
  joints: { parent: number; child: number }[],
  links: ({ bone: number; childBone: number } | null)[],
  bones: SkeletonBone[],
  rotations: Map<number, Quat>,
  pieces: number,
): THREE.Quaternion[] {
  const world = boneWorldRotations(bones, rotations);
  const root = bones.findIndex((b) => b.parent === null);
  const rep: THREE.Quaternion[] = Array.from({ length: pieces }, () => (root >= 0 ? world[root].clone() : new THREE.Quaternion()));
  return joints.map((j, k) => {
    const link = links[k];
    const parentRep = rep[j.parent];
    if (!link || !world[link.childBone]) {
      rep[j.child] = parentRep.clone();
      return new THREE.Quaternion();
    }
    rep[j.child] = world[link.childBone].clone();
    return parentRep.clone().invert().multiply(world[link.childBone]);
  });
}
