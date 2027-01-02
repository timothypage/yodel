// What the connect screen asks for.

export interface Login {
  server: string;
  nickname: string;
}

export type Field = keyof Login;

export interface Problem {
  field: Field;
  text: string;
}

/**
 * Finds what is missing before we bother the server. All other rules are left to
 * the Rust side and the server, so that they can't disagree with a copy here.
 */
export function findProblem(login: Login): Problem | undefined {
  if (!login.server.trim()) {
    return { field: "server", text: "Enter the address of a server." };
  }
  if (!login.nickname.trim()) {
    return { field: "nickname", text: "Enter a nickname." };
  }
}

const SERVER_KEY = "server";
const NICKNAME_KEY = "nickname";

export function rememberedLogin(): Login {
  return {
    server: localStorage.getItem(SERVER_KEY) ?? "",
    nickname: localStorage.getItem(NICKNAME_KEY) ?? "",
  };
}

export function rememberLogin(login: Login): void {
  localStorage.setItem(SERVER_KEY, login.server);
  localStorage.setItem(NICKNAME_KEY, login.nickname);
}
