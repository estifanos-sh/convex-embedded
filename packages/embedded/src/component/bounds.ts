/** The bounds one request may ask of the component, sized to what one transaction can read. */
export const MAX_MATERIALIZE_ROWS = 128;
export const MAX_MATERIALIZE_FIELDS = 128; // Counted per row: N declared fields cap a table at 128/N rows.
