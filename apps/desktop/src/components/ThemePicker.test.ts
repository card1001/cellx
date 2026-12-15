import { expect, it } from "vitest";
import { themeFor } from "./ThemePicker";

it("follows the system until an explicit theme is chosen", () => {
  expect(themeFor("system", true)).toBe("dark");
  expect(themeFor("system", false)).toBe("light");
  expect(themeFor("light", true)).toBe("light");
  expect(themeFor("dark", false)).toBe("dark");
});
