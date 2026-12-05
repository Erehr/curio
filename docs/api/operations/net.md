# net

Plugin-only operation for reading a web address that a plugin page's own `fetch` can't read, because the site sends no CORS headers (most book, film and music catalogues, and image CDNs). Curio makes the request itself, under the same rules as the page's network access.

## net.request {#net-request}

<div class="curio-meta">
  <span class="curio-badge">Transport: Plugin page / Run token</span>
  <span class="curio-badge">Permission: network</span>
  <span class="curio-badge curio-badge--muted">Target: App</span>
  <span class="curio-badge curio-badge--muted">Callers: Plugin pages & programs</span>
  <span class="curio-badge curio-badge--muted">MCP: none</span>
</div>

Send a GET request to a public `https:` address and return the answer as text or as bytes. The rules:

- **Allowlist**: the address, and every address a redirect leads to, must match a host in `plugin.json`'s [`network[]`](../../plugins/manifest/index.md#network). An empty `network[]` allows any `https:` host, as it does for the page itself.
- **Public hosts only**: an address that resolves to this computer or the local network is refused, on every redirect too. Plain `http:` is refused.
- **No cookies**: no browser or download cookies are sent. Headers the plugin gives go to the first host only, except `Accept` and `Accept-Language`, which follow redirects.
- **Limits**: 2 MB of text or 25 MB of bytes, 60 seconds for each request unless `timeout` says less, at most 5 redirects, and 6 requests open at once per plugin.

**Parameters**

| Parameter | Type | Description |
|---|---|---|
| `url` *(required)* | `string` | Public `https:` address to GET. |
| `headers` | `Record<string, string>` | Request headers such as `Authorization`, `Accept-Language` or `User-Agent`. `Host`, `Cookie`, `Content-Length` and `Transfer-Encoding` are dropped. Default: none, with a browser's `User-Agent`. |
| `as` | `"text" \| "bytes"` | `text` returns the body as UTF-8 text with its status; `bytes` returns the body itself. Default: `text`. |
| `timeout` | `number` | Seconds the request may take, 1 to 60, so a site that sometimes never answers can be given up on and asked again. Default: `60`. |

**Returns** for `as: "text"`: `{ status: number; url: string; contentType: string; body: string; json: unknown }`:

- `status` (`number`): HTTP status of the last response. Statuses other than 2xx are returned, not thrown, so a page can tell "not found" from a failed connection.
- `url` (`string`): The address after redirects.
- `contentType` (`string`): The response's `Content-Type` header.
- `body` (`string`): The body decoded as UTF-8, invalid bytes replaced.
- `json` (`unknown`): The body parsed as JSON, or `null` when it isn't JSON.

For `as: "bytes"`: the body itself, as a `Blob` typed with the response's `Content-Type` in a plugin page, or as the raw HTTP answer for a program. A status other than 2xx is an error.

**Example request**

=== "Plugin page (text)"

    ```javascript
    const r = await curio.net.request({ url: 'https://openlibrary.org/search.json?isbn=9780141036144' })
    if (r.status === 200) console.log(r.json.docs[0].title)
    ```

=== "Plugin page (a cover)"

    ```javascript
    const cover = await curio.net.request({ url: coverUrl, as: 'bytes' })
    const dataUrl = await new Promise((done) => {
      const r = new FileReader()
      r.onload = () => done(r.result)
      r.readAsDataURL(cover)
    })
    await curio.item.setThumbnail({ ids: [item.id], data: dataUrl })
    ```

**Example response**

```json
{
  "status": 200,
  "url": "https://openlibrary.org/search.json?isbn=9780141036144",
  "contentType": "application/json",
  "body": "{\"numFound\":1,\"docs\":[...]}",
  "json": { "numFound": 1, "docs": [] }
}
```

**Errors** Returns `400 bad_request` for an unknown parameter; `403 not_allowed` outside plugin callers, without the `network` permission or when the plugin isn't loaded; `422 failed` when the address isn't `https:`, isn't in the allowlist, resolves to a private address, can't be reached, takes longer than its `timeout`, is over its size limit or (with `as: "bytes"`) answers with a status other than 2xx; or `503 busy` while the plugin already has 6 requests open.
