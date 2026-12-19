import { useMemo, useState } from 'preact/hooks';
import { api, type Destination, type FileList, type Selection } from './api';
import { Icon } from './icons';

export type Run = (task: () => Promise<void>, label?: string) => Promise<void>;
export interface Actions {
  run: Run;
  busy: string;
}

export function bytes(size: number) {
  if (size < 1024) return size + ' B';
  const unit = Math.min(4, Math.floor(Math.log2(size) / 10));
  return (size / 1024 ** unit).toFixed(1) + ' ' + ['B', 'KB', 'MB', 'GB', 'TB'][unit];
}

export function Files({ area, list, run, busy, hover }: Actions & {
  area: Destination; list: FileList; hover: Destination | null;
}) {
  const { items, skipped } = list;
  const total = useMemo(() => items.reduce((sum, item) => sum + item.size, 0), [items]);
  const [page, setPage] = useState(0);
  const pages = Math.ceil(items.length / 20);
  const current = Math.max(0, Math.min(page, pages - 1));
  const phone = area === 'phone';
  const target = phone ? '手机共享区' : '电脑待发区';
  const choose = (what: Selection) => run(() => api.add(area, what), area);
  const remove = (name?: string) => run(() => api.remove(area, name));
  const summary = Object.entries(skipped).map(([label, count]) => count + ' 项' + label).join('、');
  return <div class="files" aria-label={target} role="group">
    <div class={'drop' + (hover === area ? ' active' : '')}>
      <Icon name="upload" size={19} />
      <span>{busy === area ? '正在选择或检查文件…' : hover === area ? '松开以添加到' + target :
        phone ? '拖入文件或文件夹，发布给手机' : '拖入文件或文件夹，仅发送给电脑'}</span>
      <button disabled={!!busy} onClick={() => choose('files')}>选择文件</button>
      <button disabled={!!busy} onClick={() => choose('folders')}>选择文件夹</button>
    </div>
    {!!items.length && <ul class="items" aria-label={phone ? '已发布文件' : '电脑待发文件'}>
      {items.slice(current * 20, current * 20 + 20).map(item =>
        <li key={item.name}>
          <Icon name="file" size={15} /><span class="ellipsis" title={item.name}>{item.name}</span>
          <small>{bytes(item.size)}</small>
          <button class="plain compact" disabled={!!busy} aria-label={'移除 ' + item.name}
            onClick={() => remove(item.name)}><Icon name="close"/></button>
        </li>)}
    </ul>}
    <div class="summary">
      <span>{phone ? '已发布' : '待发送'} {items.length} 个文件{items.length > 0 && ' · ' + bytes(total)}</span>
      {pages > 1 && <>
        <button class="plain" disabled={!current} onClick={() => setPage(current - 1)}>上一页</button>
        {current + 1} / {pages}
        <button class="plain" disabled={current + 1 >= pages} onClick={() => setPage(current + 1)}>下一页</button>
      </>}
      <button class="plain" disabled={!!busy || (!items.length && !summary)}
        onClick={() => { setPage(0); void remove(); }}>清空</button>
    </div>
    {summary && <div class="notice" role="status">已跳过 {summary}</div>}
  </div>;
}
