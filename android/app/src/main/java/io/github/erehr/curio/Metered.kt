package io.github.erehr.curio

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities

/** Tells the engine of another network, and whether what is loaded now may cost something, as over mobile data. */
object Metered {
    fun follow(context: Context) {
        val manager = context.getSystemService(ConnectivityManager::class.java)
        Native.metered(manager.isActiveNetworkMetered)
        manager.registerDefaultNetworkCallback(object : ConnectivityManager.NetworkCallback() {
            override fun onAvailable(network: Network) = Native.network()

            override fun onCapabilitiesChanged(network: Network, has: NetworkCapabilities) = Native.metered(!has.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED))
        })
    }
}
