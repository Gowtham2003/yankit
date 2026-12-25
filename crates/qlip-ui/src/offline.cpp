// The QML engine never gets to the network. qlip only shows local content, and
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
        qWarning("qlip: refused to load something from the network");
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

extern "C" void qlip_stay_offline(QQmlApplicationEngine *engine)
{
    static Factory factory; // outlives the engine
    engine->setNetworkAccessManagerFactory(&factory);
}
