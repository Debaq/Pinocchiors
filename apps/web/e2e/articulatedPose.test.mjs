// Articulados: pose de las piezas armadas (node --experimental-strip-types)
import assert from "node:assert/strict";
import * as THREE from "three";
import { gizmoPlacement, jointFrame, poseMatrices, turnFromGizmo } from "../src/lib/articulatedPose.ts";

// Cuerpo (0), muslo (1) que cuelga del cuerpo, pie (2) que cuelga del muslo, pasador (3) del muslo
const rig = {
  labels: ["Cuerpo", "Parte 1", "Parte 2", "Pasador 1"],
  owner: [null, null, null, 1],
  joints: [
    { kind: "ball", parent: 0, child: 1, pivot: [0, 1, 0], axis: [0, -1, 0], side: [1, 0, 0] },
    { kind: "hinge", parent: 1, child: 2, pivot: [0, 0, 0], axis: [0, -1, 0], side: [1, 0, 0] },
  ],
};
const near = (a, b, msg) => a.forEach((v, i) => assert.ok(Math.abs(v - b[i]) < 1e-9, `${msg}: ${a} ≠ ${b}`));
const at = (m, p) => new THREE.Vector3(...p).applyMatrix4(m).toArray();

// Sin giros todo queda donde se armó
let m = poseMatrices(rig, [new THREE.Quaternion(), new THREE.Quaternion()]);
near(at(m[2], [0, -1, 0]), [0, -1, 0], "reposo");

// Cadera 90° sobre X: el pie gira con el muslo alrededor del centro de la cadera
const hip = new THREE.Quaternion().setFromAxisAngle(new THREE.Vector3(1, 0, 0), Math.PI / 2);
m = poseMatrices(rig, [hip, new THREE.Quaternion()]);
near(at(m[2], [0, -1, 0]), [0, 1, -2], "pie con la cadera");
near(at(m[1], [0, 0, 0]), [0, 1, -1], "rodilla con la cadera");
// El pasador va con el muslo
near(Array.from(m[3].elements), Array.from(m[1].elements), "pasador");

// La manija de la rodilla: en la rodilla movida y con su eje X (la bisagra) girado con el muslo
const knee = new THREE.Quaternion().setFromAxisAngle(new THREE.Vector3(1, 0, 0), -0.4);
const turns = [hip, knee];
m = poseMatrices(rig, turns);
const g = gizmoPlacement(rig, turns, 1, m);
near(g.position, [0, 1, -1], "manija en la rodilla");
const x = new THREE.Vector3(1, 0, 0).applyQuaternion(new THREE.Quaternion(...g.quaternion));
near(x.toArray(), [1, 0, 0], "eje de la bisagra");
// Ida y vuelta: de la manija al giro
const back = turnFromGizmo(rig, 1, m, g.quaternion);
assert.ok(back.angleTo(knee) < 1e-9, "giro de la manija");

// Los ejes de la articulación: X = lado, Z = hacia la parte que cuelga
const f = jointFrame(rig.joints[0]);
near(new THREE.Vector3(0, 0, 1).applyQuaternion(f).toArray(), [0, -1, 0], "Z del marco");
near(new THREE.Vector3(1, 0, 0).applyQuaternion(f).toArray(), [1, 0, 0], "X del marco");
console.log("articulatedPose: ok");
