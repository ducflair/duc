/** The page's side of `runInChrome`. */
export const answer = async (work: (input: any) => Promise<Uint8Array>) => {
  try {
    const input = await (await fetch("/input")).json();
    await fetch("/result", { method: "POST", body: (await work(input)) as BodyInit });
  } catch (error) {
    await fetch("/error", { method: "POST", body: String((error as Error)?.stack ?? error) });
  }
};
