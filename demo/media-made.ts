/** Whether the file at `made` is there, and no older than any of the `sources` it's made from. */
export async function upToDate(made: string, ...sources: string[]) {
  const file = Bun.file(made);
  return (await file.exists()) && sources.every((source) => Bun.file(source).lastModified <= file.lastModified);
}
