// A project's icon: its chosen emoji, or the downloaded image when the server stored one.
import { useState } from 'react';
import { cx } from './ui';

export function ProjectIcon({ project, icon, className, imageClassName }) {
  const src = project?.iconImage;
  const [failedSrc, setFailedSrc] = useState(null);
  if (src && failedSrc !== src) {
    return (
      <img
        src={src}
        alt=""
        aria-hidden="true"
        draggable={false}
        onError={() => setFailedSrc(src)}
        className={cx('inline-block shrink-0 object-cover', imageClassName ?? 'size-[1.2em] rounded-[0.28em]', className)}
      />
    );
  }
  const glyph = icon ?? project?.icon;
  if (!glyph) return null;
  return (
    <span aria-hidden="true" className={cx('inline-flex items-center justify-center leading-none', className)}>
      {glyph}
    </span>
  );
}
