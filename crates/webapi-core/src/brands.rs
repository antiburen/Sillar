//! Las excepciones de Chrome a "un `this` ajeno lanza `Illegal invocation`" (la comprobacion esta en
//! `sillar-js`, en la llamada). Las listas salen de recorrer en Chrome 159 todos los miembros de sus
//! interfaces con `{}` como `this`, tambien las que aun no estan: una nueva ya queda cubierta.

use sillar_js::{LENIENT_THIS, RETURNS_PROMISE};

/// Operaciones y atributos que devuelven promesa: la rechazan. Por interfaz, en orden.
const PROMISES: &[(&str, &str)] = &[
    ("Animation", "finished ready"),
    ("AsyncDisposableStack", "disposeAsync"),
    ("AudioContext", "close resume setSinkId suspend"),
    ("AudioDecoder", "flush"),
    ("AudioEncoder", "flush"),
    ("BackgroundFetchManager", "fetch get getIds"),
    ("BackgroundFetchRecord", "responseReady"),
    ("BackgroundFetchRegistration", "abort match matchAll"),
    ("BaseAudioContext", "decodeAudioData"),
    ("BeforeInstallPromptEvent", "prompt userChoice"),
    ("Blob", "arrayBuffer bytes text"),
    ("Bluetooth", "getAvailability requestDevice"),
    (
        "BluetoothRemoteGATTCharacteristic",
        "getDescriptor getDescriptors readValue startNotifications stopNotifications writeValue writeValueWithResponse writeValueWithoutResponse",
    ),
    ("BluetoothRemoteGATTDescriptor", "readValue writeValue"),
    ("BluetoothRemoteGATTServer", "connect getPrimaryService getPrimaryServices"),
    ("BluetoothRemoteGATTService", "getCharacteristic getCharacteristics"),
    ("BrowserCaptureMediaStreamTrack", "cropTo restrictTo"),
    ("CSSStyleSheet", "replace"),
    ("Cache", "add addAll delete keys match matchAll put"),
    ("CacheStorage", "delete has keys match open"),
    ("CaptureController", "decreaseZoomLevel forwardWheel increaseZoomLevel resetZoomLevel"),
    ("Clipboard", "read readText write writeText"),
    ("ClipboardItem", "getType"),
    ("CookieStore", "delete get getAll set"),
    ("CookieStoreManager", "getSubscriptions subscribe unsubscribe"),
    ("CrashReportContext", "initialize"),
    ("CredentialsContainer", "create get preventSilentAccess store"),
    ("CustomElementRegistry", "whenDefined"),
    ("DataTransferItem", "getAsFileSystemHandle"),
    ("Document", "exitFullscreen exitPictureInPicture hasPrivateToken hasRedemptionRecord hasStorageAccess hasUnpartitionedCookieAccess requestStorageAccess"),
    ("DocumentPictureInPicture", "requestWindow"),
    ("Element", "requestFullscreen requestPointerLock scroll scrollBy scrollIntoView scrollTo"),
    ("EyeDropper", "open"),
    ("FileSystemDirectoryHandle", "getDirectoryHandle getFileHandle removeEntry resolve"),
    ("FileSystemFileHandle", "createWritable getFile move"),
    ("FileSystemHandle", "isSameEntry queryPermission remove requestPermission"),
    ("FileSystemObserver", "observe"),
    ("FileSystemWritableFileStream", "seek truncate write"),
    ("FontData", "blob"),
    ("FontFace", "load loaded"),
    ("FontFaceSet", "load ready"),
    ("GPU", "requestAdapter"),
    ("GPUAdapter", "requestDevice"),
    ("GPUBuffer", "mapAsync"),
    ("GPUDevice", "createComputePipelineAsync createRenderPipelineAsync lost popErrorScope"),
    ("GPUQueue", "onSubmittedWorkDone"),
    ("GPUShaderModule", "getCompilationInfo"),
    ("GamepadHapticActuator", "playEffect reset"),
    ("HID", "getDevices requestDevice"),
    ("HIDDevice", "close forget open receiveFeatureReport sendFeatureReport sendReport"),
    ("HTMLImageElement", "decode"),
    ("HTMLMediaElement", "play setMediaKeys setSinkId"),
    ("HTMLVideoElement", "requestPictureInPicture"),
    ("IDBFactory", "databases"),
    ("IdleDetector", "start"),
    ("Image", "decode"),
    ("ImageCapture", "getPhotoCapabilities getPhotoSettings grabFrame takePhoto"),
    ("ImageDecoder", "completed decode"),
    ("ImageTrackList", "ready"),
    ("Ink", "requestPresenter"),
    ("Keyboard", "getLayoutMap lock"),
    ("LanguageDetector", "detect measureInputUsage"),
    ("LanguageModel", "append clone measureContextUsage prompt"),
    ("LockManager", "query request"),
    ("MIDIPort", "close open"),
    ("MediaCapabilities", "decodingInfo encodingInfo"),
    ("MediaDevices", "enumerateDevices getDisplayMedia getUserMedia"),
    ("MediaKeySession", "close closed generateRequest load remove update"),
    ("MediaKeySystemAccess", "createMediaKeys"),
    ("MediaKeys", "getStatusForPolicy setServerCertificate"),
    ("MediaSession", "setCameraActive setMicrophoneActive"),
    ("MediaStreamTrack", "applyConstraints"),
    ("NavigationPreloadManager", "disable enable getState setHeaderValue"),
    ("NavigationTransition", "committed finished"),
    ("Navigator", "clearAppBadge getBattery getInstalledRelatedApps install requestMIDIAccess requestMediaKeySystemAccess setAppBadge share"),
    ("NavigatorLogin", "setStatus"),
    ("NavigatorManagedData", "getManagedConfiguration"),
    ("NavigatorUAData", "getHighEntropyValues"),
    ("Observable", "every find first forEach last reduce some toArray"),
    ("OfflineAudioContext", "close resume startRendering suspend"),
    ("OffscreenCanvas", "convertToBlob"),
    ("PaymentManager", "enableDelegations"),
    ("PaymentRequest", "abort canMakePayment hasEnrolledInstrument show"),
    ("PaymentResponse", "complete retry"),
    ("PeriodicSyncManager", "getTags register unregister"),
    ("Permissions", "query"),
    ("PresentationReceiver", "connectionList"),
    ("PresentationRequest", "getAvailability reconnect start"),
    ("PressureObserver", "observe"),
    ("Profiler", "stop"),
    ("PushManager", "getSubscription permissionState subscribe"),
    ("PushSubscription", "unsubscribe"),
    ("RTCPeerConnection", "addIceCandidate createAnswer createOffer getStats setLocalDescription setRemoteDescription"),
    ("RTCRtpReceiver", "getStats"),
    ("RTCRtpSender", "getStats replaceTrack setParameters"),
    ("ReadableStream", "cancel pipeTo"),
    ("ReadableStreamBYOBReader", "cancel closed read"),
    ("ReadableStreamDefaultReader", "cancel closed read"),
    ("RemotePlayback", "cancelWatchAvailability prompt watchAvailability"),
    ("Request", "arrayBuffer blob bytes formData json text"),
    ("Response", "arrayBuffer blob bytes formData json text"),
    ("SVGImageElement", "decode"),
    ("Scheduler", "postTask yield"),
    ("ScreenOrientation", "lock"),
    ("Serial", "getPorts requestPort"),
    ("SerialPort", "close forget getSignals open setSignals"),
    ("ServiceWorkerContainer", "getRegistration getRegistrations ready register"),
    ("ServiceWorkerRegistration", "getNotifications showNotification unregister update"),
    ("StorageBucket", "estimate expires getDirectory persist persisted setExpires"),
    ("StorageBucketManager", "delete keys open"),
    ("StorageManager", "estimate getDirectory persist persisted"),
    (
        "SubtleCrypto",
        "decapsulateBits decapsulateKey decrypt deriveBits deriveKey digest encapsulateBits encapsulateKey encrypt exportKey generateKey getPublicKey importKey sign unwrapKey verify wrapKey",
    ),
    ("Summarizer", "measureInputUsage summarize"),
    ("SyncManager", "getTags register"),
    ("Translator", "measureInputUsage translate"),
    ("USB", "getDevices requestDevice"),
    (
        "USBDevice",
        "claimInterface clearHalt close controlTransferIn controlTransferOut forget isochronousTransferIn isochronousTransferOut open releaseInterface reset selectAlternateInterface selectConfiguration transferIn transferOut",
    ),
    ("VideoDecoder", "flush"),
    ("VideoEncoder", "flush"),
    ("VideoFrame", "copyTo"),
    ("ViewTransition", "finished ready updateCallbackDone"),
    ("WakeLock", "request"),
    ("WakeLockSentinel", "release"),
    ("WebGL2RenderingContext", "makeXRCompatible"),
    ("WebGLRenderingContext", "makeXRCompatible"),
    ("WebSocketStream", "closed opened"),
    ("WebTransport", "closed createBidirectionalStream createUnidirectionalStream draining exportKeyingMaterial ready"),
    ("WebTransportReceiveStream", "getStats"),
    ("WebTransportSendGroup", "getStats"),
    ("WebTransportSendStream", "getStats"),
    ("Window", "createImageBitmap fetch getScreenDetails queryLocalFonts scroll scrollBy scrollTo showDirectoryPicker showOpenFilePicker showSaveFilePicker"),
    ("Worklet", "addModule"),
    ("WritableStream", "abort close"),
    ("WritableStreamDefaultWriter", "abort close closed ready write"),
    ("XRFrame", "createAnchor"),
    ("XRHitTestResult", "createAnchor"),
    ("XRSession", "end initiateRoomCapture requestHitTestSource requestHitTestSourceForTransientInput requestLightProbe requestReferenceSpace"),
    ("XRSystem", "isSessionSupported requestSession"),
];

/// Las marcas del miembro `member` de `interface` (`Window` para lo que es propio de la ventana).
pub fn member_flags(interface: &str, member: &str) -> u8 {
    // `[LegacyLenientThis]`.
    if matches!(member, "onmouseenter" | "onmouseleave") || (interface == "Document" && member == "onreadystatechange") {
        return LENIENT_THIS;
    }
    match PROMISES.binary_search_by_key(&interface, |p| p.0) {
        Ok(i) if PROMISES[i].1.split(' ').any(|m| m == member) => RETURNS_PROMISE,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_is_sorted_and_answers() {
        assert!(PROMISES.windows(2).all(|w| w[0].0 < w[1].0));
        assert_eq!(member_flags("Response", "json"), RETURNS_PROMISE);
        assert_eq!(member_flags("Response", "status"), 0);
        assert_eq!(member_flags("HTMLElement", "onmouseenter"), LENIENT_THIS);
        assert_eq!(member_flags("Window", "onreadystatechange"), 0);
    }
}
