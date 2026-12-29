import { answer } from "../page";

/** Compares two PNG files over white, where either is not transparent. */
answer(async (pictures: string[]) => {
  const images = await Promise.all(pictures.map(async (data) => createImageBitmap(await (await fetch(`data:image/png;base64,${data}`)).blob())));
  const { width, height } = images[0];
  if (images[1].width !== width || images[1].height !== height) throw new Error("The pictures differ in size");
  const [a, b] = images.map((image) => {
    const context = new OffscreenCanvas(width, height).getContext("2d")!;
    context.drawImage(image, 0, 0);
    return context.getImageData(0, 0, width, height).data;
  });
  const overWhite = (data: Uint8ClampedArray, i: number, k: number) => 255 + ((data[i + k] - 255) * data[i + 3]) / 255;
  let sum = 0, wrong = 0, count = 0;
  for (let i = 0; i < a.length; i += 4) {
    if (!a[i + 3] && !b[i + 3]) continue;
    const difference = Math.max(...[0, 1, 2].map((k) => Math.abs(overWhite(a, i, k) - overWhite(b, i, k))));
    sum += difference;
    wrong += Number(difference > 32);
    count++;
  }
  return new TextEncoder().encode(JSON.stringify({ mean: sum / count, wrong: wrong / count }));
});
