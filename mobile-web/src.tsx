import { render } from 'preact';
import { useEffect, useState, useRef } from 'preact/hooks';
import { sha256 } from '@noble/hashes/sha2.js';
import { bytesToHex } from '@noble/hashes/utils.js';
import { zipSync } from 'fflate';
import './style.css';

const block = 4194304,
  sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
let token = sessionStorage.token || '';
const secret = location.hash.slice(1);
history.replaceState(null, '', '/');
async function request(
  path: string,
  method = 'GET',
  data?: unknown,
  signal?: AbortSignal,
) {
  const binary = data instanceof Blob;
  const r = await fetch('/api/v1' + path, {
    method,
    signal,
    headers: {
      Authorization: 'Bearer ' + token,
      ...(binary ? {} : { 'Content-Type': 'application/json' }),
    },
    body: binary ? data : JSON.stringify(data),
  });
  if (!r.ok) throw Error((await r.text()) || '连接失败，请重新扫码');
  return r;
}
const json = async (...args: Parameters<typeof request>) =>
  (await request(...args)).json();
type Access = { approved: boolean; upload: boolean; download: boolean };
type Plan = {
  id: string;
  files: { offset: number; id: string; skip: boolean }[];
};
type Item = { name: string; id: string; thumb: boolean };
const resource = (item: Item, kind = 'original') =>
  '/shares/current/files/' + item.id + '/' + kind;
function Photo({ item }: { item: Item }) {
  const [src, setSrc] = useState(''),
    [full, setFull] = useState('');
  const dialog = useRef<HTMLDialogElement>(null),
    button = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    let url = '',
      alive = true;
    const observer = new IntersectionObserver((entries) => {
      if (entries.some((e) => e.isIntersecting)) {
        observer.disconnect();
        request(resource(item, item.thumb ? 'thumb' : 'original'))
          .then((r) => r.blob())
          .then((b) => {
            if (alive) setSrc((url = URL.createObjectURL(b)));
          })
          .catch(() => {});
      }
    });
    if (
      button.current &&
      (item.thumb || /\.(jpe?g|png|webp|gif)$/i.test(item.name))
    )
      observer.observe(button.current);
    return () => {
      alive = false;
      observer.disconnect();
      URL.revokeObjectURL(url);
    };
  }, [item]);
  return (
    <>
      <button
        ref={button}
        disabled={!src}
        onClick={async () => {
          dialog.current?.showModal();
          if (/\.(jpe?g|png|webp|gif)$/i.test(item.name)) {
            const blob = await (await request(resource(item))).blob();
            if (dialog.current?.open) setFull(URL.createObjectURL(blob));
          }
        }}
      >
        {src ? <img src={src} alt={item.name} /> : '原始文件'}
      </button>
      <dialog
        ref={dialog}
        onClose={() => {
          URL.revokeObjectURL(full);
          setFull('');
        }}
      >
        <img src={full || src} alt={item.name} />
        <button onClick={() => dialog.current?.close()}>关闭</button>
      </dialog>
    </>
  );
}
function save(blob: Blob, name: string) {
  const a = document.createElement('a');
  a.href = URL.createObjectURL(blob);
  a.download = name;
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 60000);
}
function App() {
  const [message, msg] = useState('正在配对…'),
    [access, setAccess] = useState<Access>(),
    [send, tab] = useState(true);
  const [plan, setPlan] = useState<Plan>(),
    [files, setFiles] = useState<File[]>([]),
    [items, setItems] = useState<Item[]>([]),
    [selected, select] = useState<string[]>([]);
  const [busy, setBusy] = useState(false),
    [progress, setProgress] = useState(0);
  const abort = useRef<AbortController | null>(null);
  async function run(action: (signal: AbortSignal) => Promise<void>) {
    const controller = new AbortController();
    abort.current = controller;
    setBusy(true);
    setProgress(0);
    try {
      await action(controller.signal);
    } catch (e) {
      msg(controller.signal.aborted ? '已取消，可重新选择续传' : String(e));
      controller.abort();
    } finally {
      setBusy(false);
    }
  }
  useEffect(() => {
    void run(async (signal) => {
      if (secret) {
        const r = await json('/pair', 'POST', {
          secret,
          name: navigator.userAgent.slice(0, 60),
        });
        sessionStorage.token = token = r.token;
        sessionStorage.code = r.code;
      }
      msg('请在电脑上核对 ' + sessionStorage.code + ' 并允许连接');
      while (!signal.aborted) {
        const state: Access = await json('/status');
        if (state.approved) {
          setAccess(state);
          tab(state.upload);
          msg('已连接');
          if (state.download) setItems(await json('/shares/current'));
          break;
        }
        await sleep(1000);
      }
    });
  }, []);
  function prepare(list: File[]) {
    setFiles(list);
    setPlan(undefined);
    void run(async (signal) => {
      const entries = [];
      for (const file of list) {
        msg('检查文件 ' + (entries.length + 1) + ' / ' + list.length);
        const h = sha256.create();
        for (let i = 0; i < file.size; i += block) {
          signal.throwIfAborted();
          h.update(
            new Uint8Array(await file.slice(i, i + block).arrayBuffer()),
          );
        }
        entries.push({
          name: file.name,
          size: file.size,
          hash: bytesToHex(h.digest()),
        });
        setProgress(entries.length / list.length);
      }
      const p: Plan = await json('/transfers', 'POST', entries, signal);
      setPlan(p);
      msg(
        '已选 ' +
          list.length +
          ' 个文件 · ' +
          (list.reduce((n, f) => n + f.size, 0) / 1048576).toFixed(1) +
          ' MB · 已存在 ' +
          p.files.filter((s) => s.skip).length +
          ' 个',
      );
    });
  }
  function upload(p: Plan) {
    void run(async (signal) => {
      const url = '/transfers/' + p.id;
      const current: Plan = await json(url);
      let cursor = 0,
        done = current.files.reduce((n, s) => n + s.offset, 0);
      const total = files.reduce((n, f) => n + f.size, 0);
      msg('发送中，请保持页面打开');
      async function worker() {
        while (cursor < files.length) {
          const n = cursor++,
            file = files[n],
            slot = current.files[n];
          for (let i = slot.offset; i < file.size; i += block) {
            const blob = file.slice(i, i + block);
            for (let attempt = 0; ; attempt++) {
              signal.throwIfAborted();
              try {
                await json(
                  url + '/files/' + slot.id + '/chunks/' + i / block,
                  'PUT',
                  blob,
                  signal,
                );
                break;
              } catch (e) {
                if (attempt === 3) throw e;
                await sleep(1000 * 2 ** attempt);
              }
            }
            done += blob.size;
            setProgress(done / total);
          }
        }
      }
      await Promise.all([worker(), worker()]);
      msg('电脑正在校验文件…');
      const count = await json(url + '/complete', 'POST', undefined, signal);
      msg('发送完成 · 新增 ' + count + ' 个文件');
      setPlan(undefined);
    });
  }
  function download(group: Item[]) {
    void run(async (signal) => {
      const data: Record<string, Uint8Array> = {};
      let size = 0;
      for (const [i, item] of group.entries()) {
        msg('正在下载 ' + (i + 1) + ' / ' + group.length);
        if (group.length === 1) {
          const tag = await json(
            '/shares/current/ticket/' + item.id,
            'POST',
            undefined,
            signal,
          );
          const a = document.createElement('a');
          a.href = '/api/v1/download/' + tag;
          a.download = item.name.split('/').pop()!;
          a.click();
          break;
        }
        const res = await request(resource(item), 'GET', undefined, signal);
        const name = item.name.split('/').pop()!;

        size += Number(res.headers.get('content-length'));
        if (size > 128 * 1024 * 1024)
          throw Error('打包限 128 MB，请分批或单张下载');
        data[i + 1 + '-' + name] = new Uint8Array(await res.arrayBuffer());
        setProgress((i + 1) / group.length);
      }
      if (group.length > 1)
        save(
          new Blob([zipSync(data, { level: 0 }).slice().buffer]),
          'PikaFolio.zip',
        );
      msg('已交给浏览器保存');
    });
  }
  return (
    <>
      <h1>
        PikaFolio <span>快传</span>
      </h1>
      <p>局域网明文连接 · 仅在私人 Wi-Fi 或个人热点使用</p>
      <section aria-live="polite">
        <strong>{message}</strong>
        {busy && access && (
          <>
            <progress value={progress} />
            <button
              onClick={() => {
                abort.current?.abort();
                if (plan)
                  void request('/transfers/' + plan.id, 'DELETE').catch(
                    () => {},
                  );
                setPlan(undefined);
              }}
            >
              取消
            </button>
          </>
        )}
      </section>
      {access && (
        <>
          <nav>
            {access.upload && (
              <button
                disabled={busy}
                className={send ? 'active' : ''}
                onClick={() => tab(true)}
              >
                发送照片
              </button>
            )}
            {access.download && (
              <button
                disabled={busy}
                className={!send ? 'active' : ''}
                onClick={() => tab(false)}
              >
                接收照片
              </button>
            )}
          </nav>
          {send ? (
            <section>
              {['选择照片', '从文件选择 RAW / 原片'].map((text, i) => (
                <label class="picker" key={text}>
                  {text}
                  <input
                    disabled={busy}
                    type="file"
                    multiple
                    accept={i ? undefined : 'image/*,video/quicktime'}
                    onChange={(e) => {
                      const input = e.currentTarget;
                      if (input.files?.length)
                        prepare([...Array.from(input.files)]);
                      input.value = '';
                    }}
                  />
                </label>
              ))}
              <small>
                请保持页面打开。系统相册可能转换原片，未选中配套 MOV
                时只传静态照片。断线后可重选相同文件续传。
              </small>
              {plan && (
                <button
                  class="primary"
                  disabled={busy}
                  onClick={() => upload(plan)}
                >
                  发送剩余 {plan.files.filter((s) => !s.skip).length} 个文件
                </button>
              )}
            </section>
          ) : (
            <>
              <p>下载后请按浏览器提示保存到相册。打包上限 128 MB。</p>
              <button
                class="primary"
                disabled={busy || !selected.length}
                onClick={() =>
                  download(items.filter((i) => selected.includes(i.id)))
                }
              >
                下载所选 · {selected.length}
              </button>
              <div class="grid">
                {items.map((item) => (
                  <article key={item.id}>
                    <Photo item={item} />
                    <label>
                      <input
                        type="checkbox"
                        checked={selected.includes(item.id)}
                        onChange={(e) =>
                          select(
                            e.currentTarget.checked
                              ? [...selected, item.id]
                              : selected.filter((id) => id !== item.id),
                          )
                        }
                      />
                      {item.name}
                    </label>
                    <button disabled={busy} onClick={() => download([item])}>
                      下载
                    </button>
                  </article>
                ))}
              </div>
            </>
          )}
        </>
      )}
    </>
  );
}
render(<App />, document.querySelector('main')!);
