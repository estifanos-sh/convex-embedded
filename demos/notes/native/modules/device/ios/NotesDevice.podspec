Pod::Spec.new do |s|
  s.name           = 'NotesDevice'
  s.version        = '0.0.0'
  s.summary        = 'The notes demo picker, pasteboard and sign-in key.'
  s.license        = 'Apache-2.0'
  s.author         = 'Convex Embedded'
  s.homepage       = 'https://estifanos.sh'
  s.platforms      = { :ios => '16.4' }
  s.swift_version  = '5.9'
  s.source         = { git: '' }
  s.static_framework = true
  s.dependency 'ExpoModulesCore'
  s.source_files = '**/*.swift'
  s.pod_target_xcconfig = { 'DEFINES_MODULE' => 'YES', 'SWIFT_COMPILATION_MODE' => 'wholemodule' }
end
