// ── Vesta: photos made small enough for one request (PEN-732) ──

/** The gateway drops a larger request without an answer. It says how much it takes when it connects. */
let maxRequestBytes = 524_288;
/** The fields around the text and the photos. */
const FIELDS_BYTES = 4_096;
/** What the photos of a message aim for: enough to read a letter, and quick to send from a phone. */
const MESSAGE_BYTES = 2_097_152;
const PHOTO_BYTES = 1_048_576;
/** Longest side in pixels and JPEG quality, best first. */
const STEPS = [
	[2048, 0.85],
	[1600, 0.8],
	[1280, 0.75],
	[1024, 0.7],
	[768, 0.65],
	[512, 0.6],
] as const;

export function setMaxRequestBytes(bytes: number | undefined): void {
	if (bytes && bytes > FIELDS_BYTES) maxRequestBytes = bytes;
}

/** What the models take. Safari reads HEIC and turns it into a JPEG here, the others cannot. */
const SENT_AS_IS = /^image\/(jpeg|png|webp|gif)$/;

/** A photo that this browser cannot open, nor the model. */
export async function isUnreadablePhoto(file: File): Promise<boolean> {
	if (SENT_AS_IS.test(file.type) || !(file.type.startsWith("image/") || /\.hei[cf]$/i.test(file.name))) return false;
	const bitmap = await createImageBitmap(file).catch(() => null);
	bitmap?.close();
	return !bitmap;
}

export function requestBytes(params: unknown): number {
	return new TextEncoder().encode(JSON.stringify(params)).length;
}

export function fitsRequest(params: unknown): boolean {
	return requestBytes(params) + FIELDS_BYTES <= maxRequestBytes;
}

interface Photo {
	file: File;
	dataUrl: string;
}

/** Null when the browser cannot read it, or it stays too large. */
async function shrink(file: File, budget: number): Promise<string | null> {
	const bitmap = await createImageBitmap(file).catch(() => null);
	if (!bitmap) return null;
	try {
		const canvas = document.createElement("canvas");
		const context = canvas.getContext("2d");
		if (!context) return null;
		for (const [side, quality] of STEPS) {
			const scale = Math.min(1, side / Math.max(bitmap.width, bitmap.height));
			canvas.width = Math.max(1, Math.round(bitmap.width * scale));
			canvas.height = Math.max(1, Math.round(bitmap.height * scale));
			context.fillStyle = "#fff";
			context.fillRect(0, 0, canvas.width, canvas.height);
			context.drawImage(bitmap, 0, 0, canvas.width, canvas.height);
			const url = canvas.toDataURL("image/jpeg", quality);
			if (url.startsWith("data:image/jpeg") && url.length <= budget) return url;
		}
		return null;
	} finally {
		bitmap.close();
	}
}

/** The photos to send in one request with `text`, and those that only fit as files. Same order as given. */
export async function fitPhotos<T extends Photo>(
	photos: readonly T[],
	text: string,
): Promise<{ fitted: T[]; asFiles: T[] }> {
	const room = maxRequestBytes - FIELDS_BYTES - requestBytes(text) - 64 * photos.length;
	let left = Math.min(room, MESSAGE_BYTES);
	const urls = new Map<T, string>();
	const bySize = [...photos].sort((a, b) => a.dataUrl.length - b.dataUrl.length);
	for (const [index, photo] of bySize.entries()) {
		const budget = Math.min(PHOTO_BYTES, left / (bySize.length - index));
		const asIs = SENT_AS_IS.test(photo.file.type) && photo.dataUrl.length <= budget;
		const url = asIs ? photo.dataUrl : await shrink(photo.file, budget);
		if (!url) continue;
		urls.set(photo, url);
		left -= url.length;
	}
	const fitted: T[] = [];
	const asFiles: T[] = [];
	for (const photo of photos) {
		const url = urls.get(photo);
		if (url) fitted.push(url === photo.dataUrl ? photo : { ...photo, dataUrl: url });
		else asFiles.push(photo);
	}
	return { fitted, asFiles };
}
