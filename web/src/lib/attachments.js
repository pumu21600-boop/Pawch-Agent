// 多模态附件基础校验与 MIME/尺寸计算纯逻辑（自 App.svelte 拆出）。

export const MAX_ATTACHMENT_BYTES = 25 * 1024 * 1024;
export const MAX_IMAGE_DIM = 1536;

export function inferAttachmentMime(fileName, rawMime = '') {
  const mime = String(rawMime || '').trim();
  if (mime && mime !== 'application/octet-stream') return mime;
  const n = String(fileName || '').toLowerCase();
  if (n.endsWith('.mp3')) return 'audio/mp3';
  if (n.endsWith('.wav')) return 'audio/wav';
  if (n.endsWith('.ogg')) return 'audio/ogg';
  if (n.endsWith('.m4a')) return 'audio/m4a';
  if (n.endsWith('.aac')) return 'audio/aac';
  if (n.endsWith('.flac')) return 'audio/flac';
  if (n.endsWith('.mp4')) return 'video/mp4';
  if (n.endsWith('.webm')) return 'video/webm';
  if (n.endsWith('.mov')) return 'video/quicktime';
  return 'application/octet-stream';
}

export function fitImageBounds(width, height, maxDim = MAX_IMAGE_DIM) {
  let w = Number(width) || 0;
  let h = Number(height) || 0;
  if (w > maxDim || h > maxDim) {
    if (w > h) {
      h = Math.round((h * maxDim) / w);
      w = maxDim;
    } else {
      w = Math.round((w * maxDim) / h);
      h = maxDim;
    }
  }
  return { w, h };
}
