const preset = require.resolve("babel-preset-expo", {
  paths: [require.resolve("expo/package.json")],
});

// The diagnostics build bundles the bench's application, whose functions import the package's own
// TypeScript, `declare` fields included. Expo's preset strips Flow types from every file and
// refuses a `declare` field; this instance runs first and drops each one, as TypeScript emits it.
module.exports = (api) => {
  api.cache(true);
  return {
    presets: [preset],
    plugins: [
      [
        require.resolve("@babel/plugin-transform-flow-strip-types", { paths: [preset] }),
        { allowDeclareFields: true },
      ],
    ],
  };
};
