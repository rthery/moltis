// ── Vesta: photos made small enough for one request (PEN-732) ──

/** The gateway drops a larger request without an answer (crates/protocol, MAX_PAYLOAD_BYTES). */
const MAX_REQUEST_BYTES = 524_288;
/** The fields around the text and the photos. */
const FIELDS_BYTES = 4_096;
/** Longest side in pixels and JPEG quality, best first. */
const STEPS = [
	[2048, 0.85],
	[1600, 0.8],
	[1280, 0.75],
	[1024, 0.7],
	[768, 0.65],
	[512, 0.6],
] as const;

export function requestBytes(params: unknown): number {
	return new TextEncoder().encode(JSON.stringify(params)).length;
}

export function fitsRequest(params: unknown): boolean {
	return requestBytes(params) + FIELDS_BYTES <= MAX_REQUEST_BYTES;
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
	let left = MAX_REQUEST_BYTES - FIELDS_BYTES - requestBytes(text) - 64 * photos.length;
	const urls = new Map<T, string>();
	const bySize = [...photos].sort((a, b) => a.dataUrl.length - b.dataUrl.length);
	for (const [index, photo] of bySize.entries()) {
		const budget = left / (bySize.length - index);
		const url = photo.dataUrl.length <= budget ? photo.dataUrl : await shrink(photo.file, budget);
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
