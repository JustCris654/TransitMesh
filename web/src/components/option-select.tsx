import type { SearchOption } from '../lib/search-options.ts'

/** One of a few values, with its label above. */
export function OptionSelect({
  id,
  label,
  options,
  value,
  onChange,
}: {
  id: string
  label: string
  options: readonly SearchOption[]
  value: number
  onChange: (value: number) => void
}) {
  return (
    <div className="search-option">
      <label className="departure__label" htmlFor={id}>
        {label}
      </label>
      <select id={id} value={value} onChange={(event) => onChange(Number(event.target.value))}>
        {options.map((option) => (
          <option key={option.value} value={option.value}>
            {option.label}
          </option>
        ))}
      </select>
    </div>
  )
}
