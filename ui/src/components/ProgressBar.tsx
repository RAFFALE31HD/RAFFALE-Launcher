import styles from "./ProgressBar.module.css";

type Props = {
  label: string;
  /** 0–100 */
  percent: number;
  detail?: string;
};

export function ProgressBar({ label, percent, detail }: Props) {
  const value = Math.max(0, Math.min(100, Math.round(percent)));
  return (
    <div className={styles.wrapper}>
      <div className={styles.header}>
        <span>{label}</span>
        {detail === undefined ? null : <span className={styles.detail}>{detail}</span>}
      </div>
      <progress className={styles.bar} aria-label={label} max={100} value={value} />
    </div>
  );
}
