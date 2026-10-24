/** The bounds one request may ask of the component, sized to what one transaction can read. */
export const MAX_MATERIALIZE_ROWS = 128;
export const MAX_MATERIALIZE_FIELDS = 128; // Counted per row: a row read in N ranges caps a request at 128/N rows.
