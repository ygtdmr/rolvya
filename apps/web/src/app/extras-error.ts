/** A refusal from the simulated controller, with a message key for the UI. */
export class ExtrasError extends Error {
  constructor(readonly key: string) {
    super(key);
  }
}
