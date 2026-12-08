export const videoWidth = 1280;
export const videoHeight = 720;
export const liveFolder = "linear-720p";
export const mediaIndex = "index-720p.json";
export const videoFile = (id: string) => `${id}-720p.mp4`;

export function artworkFile({
  id,
  kind = "poster",
  extension = "jpg",
}: {
  id: string;
  kind?: string;
  extension?: string;
}) {
  return kind === "backdrop" ? `${id}.${extension}` : `${id}-${kind}.${extension}`;
}
