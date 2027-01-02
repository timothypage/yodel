import { expect, test } from "vitest";

import { findProblem } from "./login";

test("a complete login has no problem", () => {
  expect(findProblem({ server: "example.com", nickname: "tim" })).toBeUndefined();
});

test("blank fields are found, the first one first", () => {
  expect(findProblem({ server: "", nickname: "" })?.field).toBe("server");
  expect(findProblem({ server: "  ", nickname: "tim" })?.field).toBe("server");
  expect(findProblem({ server: "example.com", nickname: " \t" })?.field).toBe("nickname");
});
