// An identity provider that lets you be whoever you like, for the tests.

import crypto from "node:crypto";
import http from "node:http";

const port = process.env.ESCROW_E2E_IDP_PORT;
const issuer = `http://localhost:${port}`;
const { privateKey, publicKey } = crypto.generateKeyPairSync("ec", { namedCurve: "P-256" });
const codes = new Map();

const encode = (value) => Buffer.from(JSON.stringify(value)).toString("base64url");

function sign(claims) {
  const text = `${encode({ alg: "ES256", kid: "main" })}.${encode(claims)}`;
  const signature = crypto.sign("sha256", Buffer.from(text), {
    key: privateKey,
    dsaEncoding: "ieee-p1363",
  });
  return `${text}.${signature.toString("base64url")}`;
}

/** Offers a link for each person, and one to turn back. */
function choose(query) {
  const back = (answer) => {
    const url = new URL(query.get("redirect_uri"));
    for (const [key, value] of Object.entries(answer)) url.searchParams.set(key, value);
    url.searchParams.set("state", query.get("state"));
    return url.href.replaceAll("&", "&amp;");
  };
  const people = ["Ada", "Grace"].map((name) => {
    const code = crypto.randomUUID();
    codes.set(code, {
      challenge: query.get("code_challenge"),
      claims: { sub: name, aud: query.get("client_id"), nonce: query.get("nonce") },
    });
    return `<a href="${back({ code })}">${name}</a>`;
  });
  return `<!doctype html><title>Who are you?</title>${people.join(" ")} <a href="${back({ error: "access_denied" })}">Cancel</a>`;
}

function redeem(form) {
  const held = codes.get(form.get("code"));
  codes.delete(form.get("code"));
  const challenge = crypto.hash("sha256", form.get("code_verifier") ?? "", "base64url");
  if (held?.challenge !== challenge) return { error: "invalid_grant" };
  const exp = Math.floor(Date.now() / 1000) + 300;
  return { token_type: "Bearer", id_token: sign({ ...held.claims, iss: issuer, exp }) };
}

const server = http.createServer(async (request, response) => {
  const url = new URL(request.url, issuer);
  const json = (value) => {
    response.writeHead(value.error ? 400 : 200, { "content-type": "application/json" });
    response.end(JSON.stringify(value));
  };
  switch (url.pathname) {
    case "/.well-known/openid-configuration":
      return json({
        issuer,
        authorization_endpoint: `${issuer}/authorize`,
        token_endpoint: `${issuer}/token`,
        jwks_uri: `${issuer}/keys`,
      });
    case "/keys":
      return json({ keys: [{ ...publicKey.export({ format: "jwk" }), kid: "main" }] });
    case "/authorize":
      response.writeHead(200, { "content-type": "text/html" });
      return response.end(choose(url.searchParams));
    case "/token": {
      let body = "";
      for await (const chunk of request) body += chunk;
      return json(redeem(new URLSearchParams(body)));
    }
    default:
      response.writeHead(404);
      return response.end();
  }
});
server.listen(port, "localhost");
for (const signal of ["SIGTERM", "SIGINT"]) process.on(signal, () => process.exit(0));
