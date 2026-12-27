// The QML engine never gets to the network. yankit only shows local content, and
// copied HTML is cleaned before it is shown (rich.rs); this is the second
// barrier should an address slip through.
#include <QtNetwork/QNetworkAccessManager>
#include <QtNetwork/QNetworkRequest>
#include <QtQml/QQmlApplicationEngine>
#include <QtQml/QQmlNetworkAccessManagerFactory>

namespace {
class Offline : public QNetworkAccessManager
{
public:
    using QNetworkAccessManager::QNetworkAccessManager;

protected:
    QNetworkReply *createRequest(Operation op, const QNetworkRequest &request, QIODevice *data) override
    {
        const QString scheme = request.url().scheme();
        if (scheme == u"data" || scheme == u"qrc" || scheme == u"file")
            return QNetworkAccessManager::createRequest(op, request, data);
        qWarning("yankit: refused to load something from the network");
        QNetworkRequest refused(request);
        refused.setUrl(QUrl()); // fails at once
        return QNetworkAccessManager::createRequest(op, refused, data);
    }
};

class Factory : public QQmlNetworkAccessManagerFactory
{
public:
    QNetworkAccessManager *create(QObject *parent) override { return new Offline(parent); }
};
}

extern "C" void yankit_prepare_engine(QQmlApplicationEngine *engine)
{
    static Factory factory; // outlives the engine
    engine->setNetworkAccessManagerFactory(&factory);
    // Where dev.yankit is. Qt looks there by itself since 6.5.
    engine->addImportPath(QStringLiteral("qrc:/qt/qml"));
}

// Whether loading worked; errors were already printed.
extern "C" bool yankit_is_loaded(const QQmlApplicationEngine *engine)
{
    return !engine->rootObjects().isEmpty();
}
