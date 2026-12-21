// Copyright 2024 Convex, Inc. Licensed under the Apache License, Version 2.0 (LICENSE).
// Modified by Estifanos, LLC from https://github.com/get-convex/convex-mobile/blob/main/android/convexmobile/src/main/java/dev/convex/android/testing/FakeFfiClient.kt:
// the package is sh.estifanos.convex.embedded.testing, and the file is a test source. See NOTICE.

package sh.estifanos.convex.embedded.testing

import sh.estifanos.convex.embedded.AuthTokenProvider
import sh.estifanos.convex.embedded.MobileConvexClientInterface
import sh.estifanos.convex.embedded.NoPointer
import sh.estifanos.convex.embedded.OptimisticLocalStore
import sh.estifanos.convex.embedded.QuerySubscriber
import sh.estifanos.convex.embedded.SubscriptionHandle
import sh.estifanos.convex.embedded.toJsonElement
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json

class FakeFfiClient : MobileConvexClientInterface {
    val subscriptions = mutableMapOf<CallKey, QuerySubscriber>()
    val actions = mutableMapOf<String, Map<String, String>>()
    val mutations = mutableMapOf<String, Map<String, String>>()
    var receivedAuthProvider: AuthTokenProvider? = null

    override suspend fun action(name: String, args: Map<String, String>): String {
        actions[name] = args
        return Json.encodeToString<Unit?>(null)
    }

    override suspend fun mutation(name: String, args: Map<String, String>): String {
        mutations[name] = args
        return Json.encodeToString<Unit?>(null)
    }

    override suspend fun mutation(
        name: String,
        args: Map<String, String>,
        optimisticUpdate: OptimisticLocalStore.() -> Unit,
    ): String = mutation(name, args)

    override suspend fun query(name: String, args: Map<String, String>): String {
        TODO("Not yet implemented")
    }

    override suspend fun upload(url: String, bytes: ByteArray, contentType: String): String {
        TODO("Not yet implemented")
    }

    override suspend fun setAuth(token: String?) {
        receivedAuthProvider = null
    }

    override suspend fun setAuthCallback(provider: AuthTokenProvider?) {
        receivedAuthProvider = provider
    }

    override suspend fun subscribe(
        name: String,
        args: Map<String, String>,
        subscriber: QuerySubscriber
    ): SubscriptionHandle {
        val subscriptionKey = CallKey(name, args)
        subscriptions[subscriptionKey] = subscriber
        return object : SubscriptionHandle(NoPointer) {
            override fun cancel() {
                subscriptions.remove(subscriptionKey)
            }
        }
    }

    fun sendSubscriptionData(name: String, args: Map<String, Any?>, data: String) {
        subscriptions[CallKey(
            name,
            args.mapValues { it.value.toJsonElement().toString() })]!!.onUpdate(data)
    }

    fun sendSubscriptionError(
        name: String,
        args: Map<String, Any?>,
        errorMessage: String,
        errorData: String? = null
    ) {
        subscriptions[CallKey(
            name,
            args.mapValues { it.value.toJsonElement().toString() })]!!.onError(
            errorMessage,
            errorData
        )
    }

    fun hasSubscriptionFor(name: String, args: Map<String, Any?>) = subscriptions.contains(
        CallKey(
            name,
            args.mapValues { it.value.toJsonElement().toString() })
    )

    fun subscriptionRequestsFor(name: String): Iterable<CallKey> {
        return subscriptions.keys.filter { key -> key.name == name }
    }
}

data class CallKey(val name: String, val args: Map<String, String>)