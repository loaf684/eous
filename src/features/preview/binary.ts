/**
 * Decoders for the little-endian base64 buffers the Rust preview commands send.
 *
 * `atob` is the only base64 step available in the webview; decoding straight
 * into a typed array over the byte buffer avoids a second copy of every vertex
 * buffer.
 */

function toBytes(base64: string): Uint8Array {
  const binary = atob(base64);
  const bytes = new Uint8Array(binary.length);
  for (let index = 0; index < binary.length; index += 1) {
    bytes[index] = binary.charCodeAt(index);
  }
  return bytes;
}

export function decodeFloat32(base64: string): Float32Array {
  return new Float32Array(toBytes(base64).buffer);
}

export function decodeUint32(base64: string): Uint32Array {
  return new Uint32Array(toBytes(base64).buffer);
}
