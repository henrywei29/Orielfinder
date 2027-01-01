// Keep the filename handler on the browser event's call stack.
export function whenActive(run) {
  return run();
}

export function onTurnChange() {}
