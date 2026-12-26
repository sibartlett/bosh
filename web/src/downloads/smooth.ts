/** Whether the browser plays a file with this video smoothly, by its Media Capabilities; null where it can't say. */
export async function smooth(video: VideoConfiguration): Promise<boolean | null> {
  try {
    const info = await navigator.mediaCapabilities.decodingInfo({ type: "file", video });
    return info.supported && info.smooth;
  } catch {
    return null;
  }
}
